//! Machines (spec §6.5) beyond the reference corpus: transitions that suspend on the
//! host and commit only after it answers, failed and refused answers that leave the
//! state as it was, reentrancy, checked (elaborated) reply completion, and the
//! checkers example played end to end against a scripted Rust host.

use std::collections::VecDeque;

use telos_core::{Phase, Source, Span};
use telos_runtime::completion::{Insertion, Target, Wrap};
use telos_runtime::{
    Cancel, HostRequest, Program, Run, Step, Token, Value, codes, value::format_value,
};

fn parse(text: &str) -> telos_syntax::ast::Program {
    let source = Source::new("test", text).expect("small");
    telos_syntax::parse(&source).expect("parses")
}

fn program(text: &str) -> Program {
    telos_check::prepare(&parse(text)).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn call(p: &Program, name: &str) -> String {
    match p.call(name, vec![]) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

/// Step until the run is done, failed or suspended.
fn advance(run: &mut Run, budget: u64) -> Step {
    loop {
        match run.step(budget) {
            Step::Paused => {}
            other => return other,
        }
    }
}

fn suspended(run: &mut Run) -> (Token, String) {
    match advance(run, u64::MAX) {
        Step::Suspended { token, request } => (token, show_request(&request)),
        other => panic!("expected a suspension, got {other:?}"),
    }
}

fn show_request(request: &HostRequest) -> String {
    let args: Vec<String> = request.args.iter().map(format_value).collect();
    format!("{}.{}({})", request.effect, request.op, args.join(", "))
}

fn done(run: &mut Run) -> String {
    match advance(run, u64::MAX) {
        Step::Done(v) => format_value(&v),
        other => panic!("expected a value, got {other:?}"),
    }
}

// --- host requests inside transitions ------------------------------------------------

const ATM: &str = include_str!("../../../examples/atm.telos");

#[test]
fn a_clause_suspends_on_the_host_and_commits_after_the_answer() {
    let p = program(ATM);
    let mut run = p.start("main", vec![]).expect("starts");
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Bank.Authenticate(\"1234\")");
    run.complete(token, Value::ok(Value::int(7))).expect("accepted");
    // The Authenticated(7) state is visible to the next clause.
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Bank.Withdraw(7, 50)");
    run.complete(token, Value::ok(Value::tuple(vec![Value::int(7), Value::int(50)])))
        .expect("accepted");
    assert_eq!(done(&mut run), "Ok((7, 50))");
}

#[test]
fn a_failing_host_answer_leaves_the_machine_in_its_old_state() {
    let p = program(ATM);
    let mut run = p.start("attempt", vec![]).expect("starts");
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Bank.Authenticate(\"0000\")");
    run.complete(token, Value::err(Value::error("BankError", vec![]))).expect("accepted");
    // Still Locked: Withdraw is refused without asking the host.
    assert_eq!(done(&mut run), "(Err(BankError), Err(NotAuthenticated))");
}

#[test]
fn a_transition_pauses_and_resumes_under_a_small_budget() {
    let p = program(
        "effect Tick =
            | Tick -> Int
         fn spin(n) { n == 0 ? { 0 } ?? { spin(n - 1) } }
         machine ticks() for Tick {
            state = Int
            initial 0
            n, Tick => (n + 1 + spin(200), n)
         }
         fn main() { (Tick.Tick, Tick.Tick, Tick.Tick) given ticks() }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    let mut pauses = 0;
    let value = loop {
        match run.step(7) {
            Step::Paused => pauses += 1,
            Step::Done(v) => break format_value(&v),
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(value, "(0, 1, 2)");
    assert!(pauses > 100, "{pauses} pauses");
}

// --- reentrancy, initial, cleanup -----------------------------------------------------

#[test]
fn a_request_to_the_running_instance_is_a_defect() {
    let p = program(
        "effect Echo =
            | Ask(target: Echo) -> Int
            | Value -> Int
         machine echo(value: Int) for Echo {
            state = Int
            initial value
            n, Ask(target) => (n, target.Value)
            n, Value => (n, n)
         }
         fn other() { (Echo.Ask(outer) given echo(2)) given echo(1) as outer }
         fn own() { Echo.Ask(me) given echo(1) as me }",
    );
    assert_eq!(call(&p, "other"), "1");
    assert_eq!(
        call(&p, "own"),
        "self-request: Defect: machine echo received <op Echo.Value()> from inside its own clause"
    );
}

#[test]
fn initial_must_be_one_of_the_states() {
    let p = program(
        "effect Door =
            | Open
         machine door() for Door {
            state =
                | Shut
                | Ajar
            initial 5
            _, Open => Ajar
         }
         fn main() { Door.Open given door() }",
    );
    assert_eq!(
        call(&p, "main"),
        "type-mismatch: machine door: initial must be one of its states, got 5"
    );
}

#[test]
fn an_installation_ends_with_its_body_even_when_a_reference_escapes() {
    let p = program(
        "effect Count =
            | Get -> Int
         machine count() for Count {
            state = Int
            initial 1
            n, Get => (n + 1, n)
         }
         fn main() {
            let r = {
                Count.Get
                me
            } given count() as me
            r.Get
         }",
    );
    assert_eq!(call(&p, "main"), "inactive-installation: Installation is no longer active");
}

#[test]
fn the_state_survives_collections() {
    // The state holds a closure whose scope only the state cell keeps alive.
    let p = program(
        "effect Keep =
            | Peek -> Int
         fn churn(n) { n == 0 ? { 0 } ?? { let f = fn { n }
          churn(n - 1) } }
         fn make(k) { let base = k * 2
          fn { base + 1 } }
         machine keep() for Keep {
            state = _
            initial make(20)
            f, Peek => (f, f())
         }
         fn main() { { let a = Keep.Peek
          churn(50000)
          (a, Keep.Peek) } given keep() }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    assert_eq!(done(&mut run), "(41, 41)");
    assert!(run.machine().heap().collections() > 5);
}

// --- checked programs: reply completion ----------------------------------------------

const GAUGE: &str = "error Empty
effect Gauge =
    | Fill(n: Int) -> Result<Unit, Empty>
    | Read -> Result<Int, Empty>
    | Peek -> Int
machine gauge() for Gauge {
    state = Int
    initial 0
    n, Fill(0) => Empty
    n, Fill(k) => n + k
    0, Read => Empty
    n, Read => (n, n)
    n, Peek => (n, n)
}
fn main() { (Gauge.Read, Gauge.Fill(0), Gauge.Fill(3), Gauge.Read, Gauge.Peek) given gauge() }
";

fn span_of(text: &str, needle: &str) -> Span {
    let start = u32::try_from(text.find(needle).expect("occurs")).expect("small");
    Span { start, end: start + u32::try_from(needle.len()).expect("small") }
}

#[test]
fn a_checked_program_wraps_exactly_the_recorded_replies() {
    // The checker records `Ok` for the reply of `Read`, a `Result<Int, Empty>`; `Peek`
    // answers `Int` plainly. A `Unit` payload answers `Ok(())` by its declaration.
    let read = span_of(GAUGE, "(n, n)\n    n, Peek");
    let read = Span { start: read.start, end: read.start + 6 };
    let insertions = [Insertion { span: read, wrap: Wrap::Ok, target: Target::Reply }];
    let p = Program::load_elaborated(&parse(GAUGE), insertions).expect("loads");
    assert_eq!(call(&p, "main"), "(Err(Empty), Err(Empty), Ok(()), Ok(3), 3)");
    // Unchecked, the reference's rule wraps the fallible reply at run time.
    assert_eq!(call(&program(GAUGE), "main"), "(Err(Empty), Err(Empty), Ok(()), Ok(3), 3)");
}

#[test]
fn a_checked_program_does_not_wrap_a_reply_the_checker_left_alone() {
    let p = Program::load_elaborated(&parse(GAUGE), []).expect("loads");
    assert_eq!(call(&p, "main"), "(Err(Empty), Err(Empty), Ok(()), 3, 3)");
}

#[test]
fn a_reply_insertion_names_the_clause_body_even_when_it_is_a_block() {
    // The checker records a reply completion at the clause body, here a whole block,
    // not at the block's tail expression.
    let text = "error Empty
         effect E =
            | Get -> Result<Int, Empty>
         machine m() for E {
            state = Int
            initial 4
            n, Get => {
                let next = n + 1
                (next, n)
            }
         }
         fn main() { E.Get given m() }";
    let start = u32::try_from(text.find("{\n                let").expect("block")).expect("small");
    let end = u32::try_from(text.find("n)\n            }").expect("end")).expect("small") + 16;
    assert_eq!(&text[start as usize..end as usize].chars().last(), &Some('}'));
    let insertions =
        [Insertion { span: Span { start, end }, wrap: Wrap::Ok, target: Target::Reply }];
    let p = Program::load_elaborated(&parse(text), insertions).expect("loads");
    assert_eq!(call(&p, "main"), "Ok(4)");
}

#[test]
fn a_unit_transition_from_a_tuple_state_keeps_the_whole_tuple() {
    // §6.5: the declared `Unit` payload, not the value's shape, says the clause value
    // is the next state; aliases of the payload and the state are seen through.
    let text = "error Full
         type Done = Unit
         type Pair<A> = (A, A)
         effect C =
            | Bump -> Done
            | Try -> Result<Unit, Full>
            | Maybe -> Unit?
            | Read -> Pair<Int>
         machine m() for C {
            state = Pair<Int>
            initial (0, 0)
            (a, b), Bump => (a + 1, b)
            (a, b), Try => a > 1 ? { Full } ?? { (a + 1, b + 1) }
            (a, b), Maybe => (a, b + 10)
            s, Read => (s, s)
         }
         fn main() { { C.Bump
            let t = C.Try
            let u = C.Try
            let o = C.Maybe
            (t, u, o, C.Read) } given m() }";
    let expected = "(Ok(()), Err(Full), Some(()), (2, 11))";
    assert_eq!(call(&program(text), "main"), expected);
    assert_eq!(call(&Program::load_elaborated(&parse(text), []).expect("loads"), "main"), expected);
}

#[test]
fn a_reply_insertion_on_a_non_pair_is_a_defect() {
    let text = "effect E =
            | Get -> Int
         machine m() for E {
            state = Int
            initial 0
            n, Get => n
         }
         fn main() { E.Get given m() }";
    let body = span_of(text, "n\n         }");
    let body = Span { start: body.start, end: body.start + 1 };
    let insertions = [Insertion { span: body, wrap: Wrap::Ok, target: Target::Reply }];
    let p = Program::load_elaborated(&parse(text), insertions).expect("loads");
    assert_eq!(
        call(&p, "main"),
        "type-mismatch: A transition must return (next state, reply), got 0"
    );
}

// --- checkers, end to end ------------------------------------------------------------

const CHECKERS: &str = include_str!("../../../examples/checkers/checkers.telos");

/// The example loaded as a host loads it: through the checker, which links the
/// traversal prelude (`reversed`) and elaborates what the example leaves implicit
/// (a `Piece` where a `Piece?` is expected).
fn checked_program(text: &str) -> Program {
    let source = Source::new("checkers", text).expect("small");
    let loaded = telos_check::load(&source, telos_check::LoadPolicy::RequireVerified)
        .unwrap_or_else(|e| panic!("checkers loads: {:?}", e.diagnostics));
    Program::load_checked(&loaded.into_checked().0).expect("loads")
}
const BLACK: &str = "Man(Black)";
const WHITE: &str = "Man(White)";

// Set up positions using the same immutable board operations as the real game.
fn scenario(first: &str, pieces: &[(&str, &str)]) -> Program {
    let setup: String = pieces
        .iter()
        .map(|(square, piece)| {
            let col = square.as_bytes()[0] - b'a' + 1;
            let row = &square[1..];
            format!("board = put(board, {{ row: {row}, col: {col} }}, Some({piece}))\n")
        })
        .collect();
    checked_program(&format!(
        "{CHECKERS}
        fn scenario() requires Terminal {{
            mut board = empty_board()
            {setup}
            play_game() given game({first}, board)
        }}"
    ))
}

#[derive(Default)]
struct Host {
    lines: VecDeque<&'static str>,
    writes: Vec<String>,
}

impl Host {
    fn new(lines: &[&'static str]) -> Self {
        Self { lines: lines.iter().copied().collect(), ..Self::default() }
    }

    fn prompts(&self) -> Vec<&str> {
        self.writes.iter().filter(|s| s.ends_with(": ")).map(String::as_str).collect()
    }

    fn last_board(&self) -> &str {
        self.writes.iter().rev().find(|s| s.starts_with("\n   a b c")).expect("board")
    }

    fn answer(&mut self, request: &HostRequest) -> Value {
        match (&*request.effect, &*request.op) {
            ("Terminal", "Write") => {
                let Value::Str(text) = &request.args[0] else { panic!("Write takes a String") };
                self.writes.push(text.to_string());
                Value::Unit
            }
            ("Terminal", "ReadLine") => match self.lines.pop_front() {
                Some(line) => Value::some(Value::list(
                    line.chars().map(|c| Value::str(&c.to_string())).collect(),
                )),
                None => Value::none(),
            },
            _ => panic!("unexpected request {}", show_request(request)),
        }
    }

    /// Run `entry(args)` to the end, answering every request. Returns the value and
    /// the deepest frame stack seen at a suspension.
    fn play(&mut self, p: &Program, entry: &str, args: Vec<Value>) -> (String, usize) {
        let mut run = p.start(entry, args).expect("starts");
        let mut deepest = 0;
        loop {
            match advance(&mut run, 1 << 16) {
                Step::Done(v) => return (format_value(&v), deepest),
                Step::Suspended { token, request } => {
                    deepest = deepest.max(run.machine().depth());
                    let answer = self.answer(&request);
                    run.complete(token, answer).expect("a well-typed answer");
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

const BLACK_PROMPT: &str = "Black to move (? help, q quit): ";
const WHITE_PROMPT: &str = "White to move (? help, q quit): ";
const AGAIN: &str = "Black, jump again from e5: ";

#[test]
fn checkers_scripted_play_refuses_bad_input_and_asks_the_same_player_again() {
    let mut host = Host::new(&["f6-e5", "nonsense", "c3-c4", "f6-e5", "c3-d4", "g7-f6", "q"]);
    let (outcome, _) = host.play(&checked_program(CHECKERS), "play", vec![]);
    assert_eq!(outcome, "Won(White, Resignation)");
    assert!(host.lines.is_empty());
    assert_eq!(
        host.prompts(),
        [
            BLACK_PROMPT,
            WHITE_PROMPT,
            WHITE_PROMPT,
            WHITE_PROMPT,
            WHITE_PROMPT,
            BLACK_PROMPT,
            BLACK_PROMPT
        ]
    );
    let output = host.writes.concat();
    for message in [
        "Checkers: Black moves first. Type ? for help.",
        "Could not read that. Type a move like f6-e5, ? for help, or q to quit.",
        "Move diagonally: one square, or two to jump.",
        "You have no piece on that square.",
        "A jump is available, and jumping is mandatory.",
        "Black quits. White wins.",
    ] {
        assert!(output.contains(message), "{message}");
    }
    assert!(host.last_board().contains("7  b   b   b   b    7"));
    assert!(host.last_board().contains("5  .   .   b   .    5\n4    .   w   .   .  4"));
}

#[test]
fn checkers_multi_jump_keeps_the_jumping_piece_and_ends_the_game() {
    let p = scenario("Black", &[("c7", BLACK), ("a5", BLACK), ("d6", WHITE), ("d4", WHITE)]);
    let mut host = Host::new(&["c7-e5", "a5-b4", "e5-f4", "e5-c3", "q"]);
    let (outcome, _) = host.play(&p, "scenario", vec![]);
    assert_eq!(outcome, "Won(Black, NoLegalMoves)");
    assert_eq!(host.prompts(), [BLACK_PROMPT, AGAIN, AGAIN, AGAIN]);
    let output = host.writes.concat();
    assert!(output.contains("You must keep jumping with the piece that just jumped."));
    assert!(output.contains("You must jump again with this piece."));
    assert!(output.ends_with("White has no legal moves. Black wins!\n"));
    assert_eq!(host.lines, ["q"], "the game ended before the last line");
    assert!(
        host.last_board()
            .contains("5  b   .   .   .    5\n4    .   .   .   .  4\n3  .   b   .   .    3")
    );
    assert!(!host.last_board().contains('w'));
}

#[test]
fn checkers_help_and_resigning_mid_jump() {
    let p = scenario("Black", &[("c7", BLACK), ("d6", WHITE), ("d4", WHITE), ("h2", WHITE)]);
    let mut host = Host::new(&["?", "c7-e5", "q"]);
    let (outcome, _) = host.play(&p, "scenario", vec![]);
    assert_eq!(outcome, "Won(White, Resignation)");
    assert!(host.writes.concat().contains("Jumping is mandatory."));
    assert!(host.writes.concat().ends_with("Black quits. White wins.\n"));
    assert_eq!(host.prompts(), [BLACK_PROMPT, BLACK_PROMPT, AGAIN]);
}

#[test]
fn checkers_crowning_ends_the_turn_even_mid_capture() {
    let p = scenario("Black", &[("c3", BLACK), ("d2", WHITE), ("f2", WHITE)]);
    let mut host = Host::new(&["c3-e1", "q"]);
    let (outcome, _) = host.play(&p, "scenario", vec![]);
    assert_eq!(outcome, "Won(Black, Resignation)");
    assert!(host.last_board().contains("1  .   .   B   .    1"), "crowned");
    assert!(host.writes.concat().contains("Crowned! That piece is now a king."));
    assert_eq!(host.prompts(), [BLACK_PROMPT, WHITE_PROMPT], "White moves next");
}

#[test]
fn checkers_a_player_with_no_legal_moves_loses_at_installation() {
    let p = scenario(
        "White",
        &[("d2", WHITE), ("c3", BLACK), ("e3", BLACK), ("b4", BLACK), ("f4", BLACK)],
    );
    let mut host = Host::new(&["c3-d4"]);
    let (outcome, _) = host.play(&p, "scenario", vec![]);
    assert_eq!(outcome, "Won(Black, NoLegalMoves)");
    assert!(host.prompts().is_empty());
    assert_eq!(host.lines, ["c3-d4"]);
    assert!(host.writes.concat().ends_with("White has no legal moves. Black wins!\n"));
}

#[test]
fn checkers_a_long_game_is_one_run_with_a_shallow_stack() {
    let p = scenario("Black", &[("a1", "King(Black)"), ("h8", "King(White)")]);
    let mut lines = Vec::new();
    for _ in 0..500 {
        lines.extend(["a1-b2", "h8-g7", "b2-a1", "g7-h8"]);
    }
    lines.push("q");
    let mut host = Host::new(&lines);
    let (outcome, deepest) = host.play(&p, "scenario", vec![]);
    assert_eq!(outcome, "Won(White, Resignation)");
    assert_eq!(host.prompts().len(), 2001);
    assert!(host.lines.is_empty());
    assert!(host.writes.concat().ends_with("Black quits. White wins.\n"));
    assert_eq!(host.last_board(), host.writes[0]);
    assert_eq!(host.writes.iter().filter(|s| s.starts_with("\n   a b c")).count(), 2001);
    assert!(deepest < 1000, "{deepest} frames at the deepest request");
}

#[test]
fn checkers_a_refused_answer_keeps_the_transition_waiting_and_cancel_unwinds_it() {
    let p = scenario("Black", &[("c3", BLACK), ("d2", WHITE)]);
    let mut host = Host::new(&["c3-e1"]);
    let mut run = p.start("scenario", vec![]).expect("starts");
    // The UI suspends while announcing the committed promotion.
    loop {
        let Step::Suspended { token, request } = advance(&mut run, u64::MAX) else {
            panic!("expected a request");
        };
        if matches!(request.args.first(), Some(Value::Str(text)) if text.starts_with("Crowned!")) {
            let bad = run.complete(token, Value::str("b")).expect_err("not Unit");
            assert_eq!((bad.phase, bad.code), (Phase::Host, codes::HOST_CALL));
            assert_eq!(bad.message, "Expected Unit for answer to Terminal.Write, got \"b\"");
            assert!(run.pending(token).is_some(), "still waiting");
            assert_eq!(run.cancel(token).expect("cancelled"), Cancel::Unwinding);
            assert!(run.complete(token, Value::Unit).is_err(), "one-shot");
            assert!(matches!(run.step(u64::MAX), Step::Cancelled));
            break;
        }
        let answer = host.answer(&request);
        run.complete(token, answer).expect("accepted");
    }
    assert_eq!(run.machine().depth(), 0);
    assert!(matches!(run.step(1), Step::Failed(_)));
}
