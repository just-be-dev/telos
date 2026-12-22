//! Behaviour the reference corpus cannot show: depth far beyond any native stack,
//! resource limits, step budgets, the collector and the host entry contract.

use telos_core::{Phase, Source};
use telos_runtime::{Collection, Limits, Program, Run, Step, Value, codes, value::format_value};

fn program(text: &str) -> Program {
    let source = Source::new("test", text).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn call(p: &Program, name: &str, args: Vec<Value>) -> String {
    match p.call(name, args) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

fn finish(run: &mut Run, budget: u64) -> (Step, u32) {
    let mut pauses = 0;
    loop {
        match run.step(budget) {
            Step::Paused => pauses += 1,
            other => return (other, pauses),
        }
    }
}

#[test]
fn a_million_levels_of_non_tail_recursion() {
    let p = program("fn count(n) { n == 0 ? { 0 } ?? { 1 + count(n - 1) } }");
    assert_eq!(call(&p, "count", vec![Value::int(1_000_000)]), "1000000");
}

#[test]
fn deep_mutual_recursion_and_tail_calls() {
    let p = program(
        "fn even(n) { n == 0 ? { true } ?? { odd(n - 1) } }\n\
         fn odd(n) { n == 0 ? { false } ?? { even(n - 1) } }\n\
         fn sum(n, acc) { n == 0 ? { acc } ?? { sum(n - 1, acc + n) } }",
    );
    assert_eq!(call(&p, "even", vec![Value::int(500_001)]), "false");
    assert_eq!(call(&p, "sum", vec![Value::int(1_000_000), Value::int(0)]), "500000500000");
}

#[test]
fn deep_values_are_built_compared_printed_and_dropped() {
    let p = program(
        "fn build(n, acc) { n == 0 ? { acc } ?? { build(n - 1, (n, acc)) } }\n\
         fn main() { build(300000, ()) == build(300000, ()) }\n\
         fn one() { build(300000, ()) }",
    );
    assert_eq!(call(&p, "main", vec![]), "true");
    let printed = call(&p, "one", vec![]);
    assert!(printed.starts_with("(1, (2, (3, "));
    assert!(printed.contains("(300000, ()))))"));
}

#[test]
fn deep_closure_chains_run_without_native_recursion() {
    // Each closure calls the previous one: a chain 200k closures long.
    let p = program(
        "fn wrap(f, n) { n == 0 ? { f } ?? { wrap(fn { f() + 1 }, n - 1) } }\n\
         fn main() { wrap(fn { 0 }, 200000)() }",
    );
    assert_eq!(call(&p, "main", vec![]), "200000");
}

#[test]
fn the_frame_limit_is_a_diagnostic_not_a_crash() {
    let p = program("fn down(n) { 1 + down(n + 1) }");
    let limits = Limits { max_frames: 10_000, ..Limits::default() };
    let mut run = p.start_with("down", vec![Value::int(0)], limits).expect("starts");
    let (step, _) = finish(&mut run, u64::MAX);
    let Step::Failed(d) = step else { panic!("expected a failure, got {step:?}") };
    assert_eq!(d.code, codes::FRAME_LIMIT);
    assert_eq!(d.phase, Phase::Runtime);
    assert!(matches!(run.step(1), Step::Failed(_)), "a finished run stays finished");
}

#[test]
fn the_heap_limit_is_a_diagnostic() {
    // Every level keeps its scope alive through the closure it passes down.
    let p = program("fn keep(n, f) { n == 0 ? { f() } ?? { keep(n - 1, fn { f() + n }) } }");
    let limits = Limits { max_scopes: 5_000, ..Limits::default() };
    let args = vec![Value::int(100_000), Value::Unit];
    let mut run = p.start_with("keep", args, limits).expect("starts");
    let (step, _) = finish(&mut run, u64::MAX);
    let Step::Failed(d) = step else { panic!("expected a failure, got {step:?}") };
    assert_eq!(d.code, codes::HEAP_LIMIT);
}

#[test]
fn a_step_budget_pauses_and_resumes_with_the_same_result() {
    let p = program("fn fib(n) { n < 2 ? { n } ?? { fib(n - 1) + fib(n - 2) } }");
    let mut run = p.start("fib", vec![Value::int(20)]).expect("starts");
    // A step is one instruction on the fast path, and the optimizer removes some:
    // a budget small enough to pause often whatever their number.
    let (step, pauses) = finish(&mut run, 500);
    let Step::Done(v) = step else { panic!("{step:?}") };
    assert_eq!(format_value(&v), "6765");
    assert!(pauses > 100, "{pauses} pauses");
}

#[test]
fn self_referential_closures_are_collected() {
    // Each level makes a closure that captures the scope holding it (a cycle), then
    // recurses in tail position, so earlier levels become garbage.
    let p = program(
        "fn spin(n) {\n\
           n == 0 ? { 0 } ?? {\n\
             mut g = fn { 1 }\n\
             g = fn { g() }\n\
             spin(n - 1)\n\
           }\n\
         }",
    );
    let mut run = p.start("spin", vec![Value::int(200_000)]).expect("starts");
    let mut peak = 0;
    loop {
        match run.step(10_000) {
            Step::Paused => peak = peak.max(run.machine().heap().live()),
            Step::Done(v) => {
                assert_eq!(format_value(&v), "0");
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    let heap = run.machine().heap();
    assert!(heap.collections() > 10, "{} collections", heap.collections());
    assert!(peak < 50_000, "peak {peak} live scopes");
}

#[test]
fn captured_cells_survive_their_block_and_collections() {
    // `cell` returns a closure over a `mut` binding of a finished call; `churn`
    // allocates enough garbage scopes to force several collections in between.
    let p = program(
        "fn cell(start) {\n\
           mut n = start\n\
           fn(write, v) {\n\
             write ? { n = v }\n\
             n\n\
           }\n\
         }\n\
         fn churn(k) { k == 0 ? { 0 } ?? { let x = k\n churn(x - 1) } }\n\
         fn main() {\n\
           let a = cell(1)\n\
           let b = cell(2)\n\
           a(true, 10)\n\
           churn(50000)\n\
           b(true, b(false, 0) + 5)\n\
           churn(50000)\n\
           (a(false, 0), b(false, 0))\n\
         }",
    );
    // The fast path allocates no scopes for `churn`, so only the reference engine
    // is sure to collect in between.
    for (p, collects) in [(p.reference(), true), (p, false)] {
        let mut run = p.start("main", vec![]).expect("starts");
        let (Step::Done(v), _) = finish(&mut run, u64::MAX) else { panic!() };
        assert_eq!(format_value(&v), "(10, 7)");
        if collects {
            assert!(run.machine().heap().collections() >= 2);
        }
    }
}

#[test]
fn host_entry_contract() {
    let p = program("fn id(x) { x }\nerror E\nfn bad() { E }");
    let d = p.start("missing", vec![]).expect_err("no such function");
    assert_eq!((d.phase, d.message.as_str()), (Phase::Host, "No function named missing"));
    let d = p.start("id", vec![]).expect_err("arity");
    assert_eq!(d.message, "id expects 1 argument(s), got 0");
    assert!(p.start("E", vec![]).is_err(), "a constructor is not an entry");
    assert_eq!(call(&p, "id", vec![Value::str("hi")]), "\"hi\"");
    assert_eq!(call(&p, "bad", vec![]), "Err(E)");
    let big =
        Value::Int(telos_runtime::Int::parse("-123456789012345678901234567890").expect("int"));
    assert_eq!(call(&p, "id", vec![big]), "-123456789012345678901234567890");
    assert_eq!(p.function("id").map(|f| f.arity()), Some(1));
}

#[test]
fn programs_are_shared_by_independent_runs() {
    let p = program("fn sq(x) { x * x }");
    let mut a = p.start("sq", vec![Value::int(3)]).expect("starts");
    let mut b = p.clone().start("sq", vec![Value::int(4)]).expect("starts");
    let (Step::Done(x), _) = finish(&mut b, 2) else { panic!() };
    let (Step::Done(y), _) = finish(&mut a, 2) else { panic!() };
    assert_eq!((format_value(&x), format_value(&y)), ("16".into(), "9".into()));
}

// Provisional: audit decisions P2, P6, P7 and P9.
#[test]
fn loops_transfers_interpolation_and_numerics() {
    let p = program(
        "fn sum(items) { mut t = 0\n for x in items { x < 0 ? { continue }\n t = t + x }\n t }\n\
         fn first_big(items) { for x in items { x > 9 ? { return Some(x) } }\n None }\n\
         fn count() { mut i = 0\n while i < 100000 { i = i + 1 }\n i }\n\
         fn find() { loop { break 42 } }\n\
         fn greet(name) { \"hi {name}, \\{ok}\" }\n\
         fn nums() { (7 / 2, -7 / 2, -7 % 2, 7 % -2, 1.5 * 2.0, 1.0 / 4.0) }\n\
         fn zero(n) { 1 / n }\n\
         fn fzero() { 1.0 / 0.0 }\n\
         fn mapped() { List.map([1, 2, 3], fn(x) { x * 10 }) }\n\
         fn early() { boundary(fn(exit) { List.each([1, 2, 3], fn(x) { x == 2 ? { exit(x) } })\n 0 }) }\n\
         fn big() { 100000000000000000000 / 3 }\n\
         fn sums() { (sum([1, -5, 2, 3]), first_big([1, 12, 30]), first_big([1])) }",
    );
    assert_eq!(call(&p, "sums", vec![]), "(6, Some(12), None)");
    assert_eq!(call(&p, "count", vec![]), "100000");
    assert_eq!(call(&p, "find", vec![]), "42");
    assert_eq!(call(&p, "greet", vec![Value::str("ann")]), "\"hi ann, {ok}\"");
    assert_eq!(call(&p, "nums", vec![]), "(3, -3, -1, 1, 3.0, 0.25)");
    assert_eq!(call(&p, "zero", vec![Value::int(0)]), "division-by-zero: Division by zero in /");
    assert_eq!(call(&p, "fzero", vec![]), "division-by-zero: Division by zero in /");
    assert_eq!(call(&p, "mapped", vec![]), "[10, 20, 30]");
    assert_eq!(call(&p, "early", vec![]), "2");
    assert_eq!(call(&p, "big", vec![]), "33333333333333333333");
}

#[test]
fn the_collection_policy_changes_collections_not_results() {
    // Every level allocates scopes that become garbage at once.
    let p = program(
        "fn spin(n, acc) {\n n == 0 ? { acc } ?? {\n let f = fn { n }\n spin(n - 1, acc + f())\n }\n}",
    );
    let run_under = |collection| {
        let limits = Limits { collection, ..Limits::default() };
        let mut run =
            p.start_with("spin", vec![Value::int(500), Value::int(0)], limits).expect("starts");
        let (step, pauses) = finish(&mut run, 1);
        let Step::Done(v) = step else { panic!("{step:?}") };
        let heap = run.machine().heap();
        (format_value(&v), heap.collections(), heap.live(), pauses)
    };
    let (adaptive, adaptive_gcs, _, steps) = run_under(Collection::Adaptive);
    let (never, never_gcs, never_live, _) = run_under(Collection::Never);
    let (forced, forced_gcs, forced_live, _) = run_under(Collection::EverySafePoint);
    assert_eq!(adaptive, "125250");
    assert_eq!((never.as_str(), forced.as_str()), ("125250", "125250"));
    assert_eq!(adaptive_gcs, 0, "too little garbage for an adaptive collection");
    assert_eq!(never_gcs, 0);
    // A collection after every step; a budget of 1 pauses after each but the last.
    assert!(forced_gcs >= u64::from(steps), "{forced_gcs} collections, {steps} steps");
    assert!(forced_live < never_live, "forced {forced_live} live scopes, never {never_live}");
}

#[test]
fn without_collection_the_heap_limit_still_ends_the_run() {
    let p = program(
        "fn spin(n) {\n n == 0 ? { 0 } ?? {\n let f = fn { n }\n spin(n - 1) + 0 * f()\n }\n}",
    );
    let limits = Limits { max_scopes: 1_000, collection: Collection::Never, ..Limits::default() };
    let mut run = p.start_with("spin", vec![Value::int(10_000)], limits).expect("starts");
    let (step, _) = finish(&mut run, u64::MAX);
    let Step::Failed(d) = step else { panic!("expected a failure, got {step:?}") };
    assert_eq!(d.code, codes::HEAP_LIMIT);
}

#[test]
fn a_for_loop_keeps_the_environments_of_its_remaining_items() {
    // The closures are reachable only through the list the loop walks: a collection
    // at every safe point must still find their scopes through the loop's frame.
    let p = program(
        "fn main() {\n mut total = 0\n for f in List.map([1, 2, 3], fn(x) { fn { x * 10 } }) {\n total = total + f()\n }\n total\n}",
    );
    for collection in [Collection::Adaptive, Collection::EverySafePoint] {
        let limits = Limits { collection, ..Limits::default() };
        let mut run = p.start_with("main", vec![], limits).expect("starts");
        let (step, _) = finish(&mut run, u64::MAX);
        let Step::Done(v) = step else { panic!("{step:?}") };
        assert_eq!(format_value(&v), "60");
    }
}

#[test]
fn tail_calls_share_a_small_stack() {
    let p = program(
        r#"
        fn sum(n, acc) {
            n > 0 ? { return sum(n - 1, acc + n) }
            acc
        }
        fn even(n) { match n { 0 => true
                               k => odd(k - 1) } }
        fn odd(n) { n == 0 ? { false } ?? { even(n - 1) } }
        fn bounce(f, n) { n == 0 ? { 42 } ?? { f(f, n - 1) } }
        fn main() { (sum(10000, 0), even(10001), bounce(fn(f, n) { bounce(f, n) }, 10000)) }
    "#,
    );
    let limits = Limits { max_frames: 16, ..Limits::default() };
    let mut run = p.start_with("main", vec![], limits).expect("starts");
    let (step, pauses) = finish(&mut run, 500);
    let Step::Done(value) = step else { panic!("{step:?}") };
    assert!(pauses > 0);
    assert_eq!(format_value(&value), "(50005000, false, 42)");
}

#[test]
fn tail_calls_keep_unchecked_completion_boundaries() {
    let p = program(
        r#"
        error Denied
        fn down(n) { n == 0 ? { 7 } ?? { down(n - 1) } }
        fn guarded(b) { b ? { Denied } ?? { down(1000) } }
        fn relay(b) { guarded(b) }
        fn main() { (relay(false), relay(true)) }
    "#,
    );
    assert_eq!(call(&p, "main", vec![]), "(Ok(7), Err(Denied))");
}
