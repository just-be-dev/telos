//! Control transfers (`break`, `continue`, `return`, a `boundary` exit; spec §7.1,
//! provisional: audit decisions P2, P6) crossing effect handlers and machines: a
//! transfer that leaves an installation ends it and restores the handler context, a
//! transfer that leaves a running clause abandons its request, a machine keeps the
//! state its committed transitions left, and transfers still work around a host
//! suspension.

use telos_core::Source;
use telos_runtime::{Program, Run, Step, Token, Value, value::format_value};

const PRELUDE: &str = "
effect Counter =
    | Next -> Int
impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}
effect Approval =
    | Wait(n: Int) -> Bool
effect Tick =
    | Tick -> Int
machine ticks() for Tick {
    state = Int
    initial 0
    n, Tick => (n + 1, n)
}
";

fn program(text: &str) -> Program {
    let source = Source::new("test", format!("{PRELUDE}{text}")).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn call(p: &Program, name: &str) -> String {
    match p.call(name, vec![]) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

fn advance(run: &mut Run) -> Step {
    loop {
        match run.step(u64::MAX) {
            Step::Paused => {}
            other => return other,
        }
    }
}

fn suspended(run: &mut Run) -> (Token, String) {
    match advance(run) {
        Step::Suspended { token, request } => {
            let args: Vec<String> = request.args.iter().map(format_value).collect();
            (token, format!("{}.{}({})", request.effect, request.op, args.join(", ")))
        }
        other => panic!("expected a suspension, got {other:?}"),
    }
}

fn done(run: &mut Run) -> String {
    match advance(run) {
        Step::Done(v) => format_value(&v),
        Step::Failed(d) => format!("{}: {}", d.code, d.message),
        other => panic!("expected an outcome, got {other:?}"),
    }
}

#[test]
fn break_and_continue_leave_an_installation_and_restore_the_outer_handler() {
    let p = program(
        "fn broken() {
            {
                mut seen = 0
                for x in [1, 2, 3] {
                    seen = { if Counter.Next == 2 { break }
                             Counter.Next } given counting_from(1)
                }
                (seen, Counter.Next)
            } given counting_from(100)
         }
         fn continued() {
            {
                mut total = 0
                for x in [1, 2, 3] {
                    { if x == 2 { continue }
                      total = total + Counter.Next } given counting_from(10 * x)
                }
                (total, Counter.Next)
            } given counting_from(100)
         }
         fn in_while() {
            {
                mut i = 0
                while true {
                    i = i + 1
                    { if Counter.Next > 1 { break } } given counting_from(i)
                }
                (i, Counter.Next)
            } given counting_from(100)
         }",
    );
    // `break` leaves the inner installation: the next Counter.Next reaches the outer one.
    assert_eq!(call(&p, "broken"), "(2, 100)");
    // 10 + 30, and the outer instance has not been asked yet.
    assert_eq!(call(&p, "continued"), "(40, 100)");
    assert_eq!(call(&p, "in_while"), "(2, 100)");
}

#[test]
fn return_leaves_nested_installations_and_clause_bodies() {
    let p = program(
        "fn early(n) {
            {
                { if Counter.Next + n > 5 { return Counter.Next * 1000 }
                  Counter.Next } given counting_from(n)
            } given counting_from(50)
         }
         fn outer() { ((early(1), early(9)), Counter.Next) given counting_from(7) }
         fn found() {
            {
                for x in [5, 6, 7] { if Counter.Next == 2 { return x } }
                0
            } given counting_from(1)
         }",
    );
    // early(1): 1 + 1 <= 5, then Next = 2. early(9): 9 + 9 > 5, returns 10 * 1000.
    // The caller's own installation is untouched.
    assert_eq!(call(&p, "outer"), "((2, 10000), 7)");
    assert_eq!(call(&p, "found"), "6");
}

#[test]
fn a_transfer_inside_a_clause_stays_inside_the_clause() {
    let p = program(
        "impl first_even() for Counter {
            Next, resume => {
                mut found = 0
                for x in [1, 3, 4, 6] { if x % 2 == 0 { found = x\n break } }
                resume(found)
            }
         }
         impl looping() for Counter {
            Next => {
                mut n = 0
                loop { n = n + 1\n if n == 3 { break } }
                n
            }
         }
         fn main() { ((Counter.Next + Counter.Next) given first_even(), Counter.Next given looping()) }",
    );
    assert_eq!(call(&p, "main"), "(8, 3)");
}

#[test]
fn a_boundary_exit_from_a_clause_abandons_the_request() {
    let p = program(
        "impl exiting(exit) for Counter {
            Next, resume => exit(-1)
         }
         fn main() {
            {
                let inner = boundary(fn(exit) {
                    let n = { Counter.Next + 1000 } given exiting(exit)
                    n + 1
                })
                (inner, Counter.Next)
            } given counting_from(5)
         }
         fn implicit() {
            {
                let inner = boundary(fn(exit) {
                    { List.each([1, 2, 3], fn(x) { if Counter.Next == 11 { exit(x) } })
                      0 } given counting_from(10)
                })
                (inner, Counter.Next)
            } given counting_from(5)
         }",
    );
    // The clause never resumes: no + 1000, no + 1; the outer instance is still at 5.
    assert_eq!(call(&p, "main"), "(-1, 5)");
    assert_eq!(call(&p, "implicit"), "(2, 5)");
}

#[test]
fn a_machine_keeps_committed_transitions_when_a_loop_breaks_out() {
    let p = program(
        "fn main() {
            {
                mut last = 0
                loop {
                    last = Tick.Tick
                    if last == 3 { break }
                }
                (last, Tick.Tick)
            } given ticks()
         }
         fn returned() -> Int {
            {
                for x in [1, 2, 3, 4] { if Tick.Tick == 2 { return x * 10 } }
                0
            } given ticks()
         }",
    );
    assert_eq!(call(&p, "main"), "(3, 4)");
    assert_eq!(call(&p, "returned"), "30");
}

#[test]
fn a_transfer_after_a_host_answer_unwinds_to_its_target() {
    let p = program(
        "fn approve() -> (Int, Int) {
            {
                mut approved = 0
                for x in [1, 2, 3, 4] {
                    if Approval.Wait(Counter.Next) == false { break }
                    approved = approved + x
                }
                (approved, Counter.Next)
            } given counting_from(1)
         }
         fn first() -> Int {
            boundary(fn(exit) {
                { List.each([7, 8, 9], fn(x) { if Approval.Wait(x) { exit(x) } })
                  0 } given counting_from(0)
            })
         }",
    );
    let mut run = p.start("approve", vec![]).expect("starts");
    for (n, answer) in [(1, true), (2, true), (3, false)] {
        let (token, request) = suspended(&mut run);
        assert_eq!(request, format!("Approval.Wait({n})"));
        run.complete(token, Value::Bool(answer)).expect("accepted");
    }
    assert_eq!(done(&mut run), "(3, 4)");

    let mut run = p.start("first", vec![]).expect("starts");
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Approval.Wait(7)");
    run.complete(token, Value::Bool(false)).expect("accepted");
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Approval.Wait(8)");
    run.complete(token, Value::Bool(true)).expect("accepted");
    assert_eq!(done(&mut run), "8");
}

#[test]
fn an_exit_that_cannot_reach_its_boundary_is_a_defect() {
    let p = program(
        "fn late() {
            let saved = boundary(fn(exit) { exit })
            saved(1)
         }",
    );
    assert_eq!(
        call(&p, "late"),
        "control: exit was called outside its boundary: the boundary has completed, or is \
         suspended in a continuation the exit cannot reach"
    );
}
