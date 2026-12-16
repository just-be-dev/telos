//! The façade checks entry arguments and host answers against the types the program
//! declares (aliases, unions with type arguments and spreads, `Option`, `Result` with
//! error sets, records), the same check for every host.

use telos::{CallError, Family, HostValue, State, load};
use telos_core::Source;

const SOURCE: &str = r#"
type Point = { x: Int, y: Int }
type Tree<A> =
    | Leaf(A)
    | Node(Tree<A>, Tree<A>)
type Ints = Tree<Int>
type Shape =
    | Circle(Float)
    | Dot
type More =
    | ..Shape
    | Star(n: Int)

error NotFound(key: String)
error Down(code: Int)
error Busy
error Fault = NotFound | Down

effect Ask =
    | Where -> Option<Point>
    | Pick -> More
    | Fetch -> Result<Int, Fault>
    | Note(text: String)

fn count(t: Ints) -> Int {
    match t {
        Leaf(_) => 1
        Node(l, r) => count(l) + count(r)
    }
}
fn more(m: More) -> More { m }
fn settle(r: Result<Int, Fault>) -> Int {
    match r {
        Ok(n) => n
        Err(_) => 0
    }
}
fn near(p: Point?) -> Int { 0 }
fn survey() -> (Option<Point>, More, Result<Int, Fault>) requires Ask {
    let at = Ask.Where
    let pick = Ask.Pick
    Ask.Note("done")
    (at, pick, Ask.Fetch)
}
"#;

fn program() -> telos::Program {
    let source = Source::new("types.telos", SOURCE).expect("source");
    load(&source).unwrap_or_else(|e| panic!("{e:?}"))
}

fn named(union: &str, tag: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Variant { family: Family::Named(union.into()), tag: tag.into(), fields }
}

fn point(x: i64, y: i64) -> HostValue {
    HostValue::Record([("x".into(), HostValue::int(x)), ("y".into(), HostValue::int(y))].into())
}

fn refusal(result: Result<impl std::fmt::Debug, CallError>) -> String {
    match result.expect_err("refused") {
        CallError::Host(d) => d.message,
        other => panic!("not a host error: {other:?}"),
    }
}

#[test]
fn arguments_follow_aliases_unions_and_error_sets() {
    let p = program();
    let leaf = |n: HostValue| named("Tree", "Leaf", vec![n]);
    let tree = named("Tree", "Node", vec![leaf(HostValue::int(1)), leaf(HostValue::int(2))]);
    assert_eq!(p.call("count", &[tree]), Ok(HostValue::int(2)));
    let bad = named("Tree", "Node", vec![leaf(HostValue::int(1)), leaf(HostValue::string("x"))]);
    assert_eq!(refusal(p.call("count", &[bad])), "Expected Int for argument t of count, got \"x\"");
    // A spread-in constructor keeps its declaring union and is a More.
    let dot = named("Shape", "Dot", Vec::new());
    assert_eq!(p.call("more", std::slice::from_ref(&dot)), Ok(dot));
    let circle = named("Shape", "Circle", vec![HostValue::int(1)]);
    assert_eq!(refusal(p.call("more", &[circle])), "Expected Float for argument m of more, got 1");
    assert_eq!(
        refusal(p.call("more", &[leaf(HostValue::int(1))])),
        "Expected More for argument m of more, got Leaf(1) of Tree"
    );
    // The error set of a Result: its members, with their declared field types.
    let down = |code: HostValue| HostValue::err(HostValue::error("Down", vec![code]));
    assert_eq!(p.call("settle", &[down(HostValue::int(5))]), Ok(HostValue::int(0)));
    assert_eq!(
        refusal(p.call("settle", &[down(HostValue::string("5"))])),
        "Expected Int for argument r of settle, got \"5\""
    );
    assert_eq!(
        refusal(p.call("settle", &[HostValue::err(HostValue::error("Busy", Vec::new()))])),
        "Expected an error of NotFound | Down for argument r of settle, got Busy"
    );
    // `T?` is Option<T>, checked inside.
    assert_eq!(p.call("near", &[HostValue::some(point(1, 2))]), Ok(HostValue::int(0)));
    assert_eq!(
        refusal(p.call("near", &[point(1, 2)])),
        "Expected Option<Point> for argument p of near, got { x: 1, y: 2 }"
    );
}

/// Answer the suspension in `state` with `wrong` (refused, so it stays pending), then
/// with `right`; the refusal and the next state.
fn answer(
    run: &mut telos::Execution,
    state: &State,
    wrong: &HostValue,
    right: &HostValue,
) -> (String, State) {
    let State::Suspended(s) = state else { panic!("not suspended: {state:?}") };
    let message = refusal(run.complete(s.token, wrong));
    (message, run.resume(s.token, right).expect("accepted"))
}

#[test]
fn answers_are_checked_against_the_declared_answer_type() {
    let p = program();
    let mut run = p.start("survey", &[], &["Ask"]).expect("starts");
    let state = run.run().expect("runs");
    let (refused, state) = answer(&mut run, &state, &point(1, 2), &HostValue::some(point(1, 2)));
    assert_eq!(refused, "Expected Option<Point> for answer to Ask.Where, got { x: 1, y: 2 }");
    let star = named("More", "Star", vec![HostValue::int(3)]);
    let (refused, state) = answer(&mut run, &state, &HostValue::int(1), &star);
    assert_eq!(refused, "Expected More for answer to Ask.Pick, got 1");
    let (refused, state) = answer(&mut run, &state, &HostValue::int(1), &HostValue::Unit);
    assert_eq!(refused, "Expected Unit for answer to Ask.Note, got 1");
    let busy = HostValue::err(HostValue::error("Busy", Vec::new()));
    let missing = HostValue::err(HostValue::error("NotFound", vec![HostValue::string("k")]));
    let (refused, state) = answer(&mut run, &state, &busy, &missing);
    assert_eq!(refused, "Expected an error of NotFound | Down for answer to Ask.Fetch, got Busy");
    let State::Done(out) = state else { panic!("not done: {state:?}") };
    assert_eq!(out, HostValue::Tuple(vec![HostValue::some(point(1, 2)), star, missing]));
}

#[test]
fn constructors_resolve_by_declaration() {
    let p = program();
    assert_eq!(p.constructor(None, "Some"), Ok(Family::Option));
    assert_eq!(p.constructor(None, "Err"), Ok(Family::Result));
    assert_eq!(p.constructor(None, "Busy"), Ok(Family::Error));
    assert_eq!(p.constructor(None, "Star"), Ok(Family::Named("More".into())));
    assert_eq!(p.constructor(Some("More"), "Dot"), Ok(Family::Named("Shape".into())));
    assert_eq!(p.constructor(Some("Ints"), "Leaf"), Ok(Family::Named("Tree".into())));
    assert_eq!(refusal(p.constructor(Some("Shape"), "Star")), "No constructor Star in Shape");
    assert_eq!(refusal(p.constructor(None, "Nope")), "No constructor or error named Nope");
}

/// `Range` (spec §2.3.7) is checked like `Int`: a list, an `Int` or a tuple of two
/// bounds is not a range, in an argument, an answer or inside another type.
#[test]
fn ranges_are_checked_as_ranges() {
    let source = Source::new(
        "ranges.telos",
        "effect Pick =\n    | Span -> Range\n\
         fn width(r: Range) -> Int { 0 }\n\
         fn widths(rs: List<Range>) -> Int { 0 }\n\
         fn asked() -> Range requires Pick { Pick.Span }\n",
    )
    .expect("source");
    let p = load(&source).unwrap_or_else(|e| panic!("{e:?}"));
    let range = |first: i64, last: i64| HostValue::Range { first: first.into(), last: last.into() };
    assert_eq!(p.call("width", &[range(3, 1)]), Ok(HostValue::int(0)));
    for (wrong, got) in [
        (HostValue::List(vec![HostValue::int(1), HostValue::int(2)]), "[1, 2]"),
        (HostValue::int(1), "1"),
        (HostValue::Tuple(vec![HostValue::int(1), HostValue::int(2)]), "(1, 2)"),
    ] {
        assert_eq!(
            refusal(p.call("width", &[wrong])),
            format!("Expected Range for argument r of width, got {got}")
        );
    }
    assert_eq!(
        refusal(p.call("widths", &[HostValue::List(vec![range(1, 2), HostValue::int(3)])])),
        "Expected Range for argument rs of widths, got 3"
    );
    let mut run = p.start("asked", &[], &["Pick"]).expect("starts");
    let state = run.run().expect("runs");
    let (refused, state) = answer(&mut run, &state, &HostValue::int(1), &range(-1, 1));
    assert_eq!(refused, "Expected Range for answer to Pick.Span, got 1");
    assert!(matches!(state, State::Done(v) if v == range(-1, 1)), "the range comes back");
}
