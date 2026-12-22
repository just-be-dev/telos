//! Bounded combinations of callable storage, lifetime, multiplicity and completion.
//! Check negative programs at the static gate and execute their positive controls.

use telos::{Limits, LoadError, Progress, load};
use telos_check::codes;
use telos_core::{Code, Source};

#[track_caller]
fn check(text: &str, expected: Result<&str, Code>) {
    let source = Source::new("callable.telos", text).expect("source");
    let loaded = load(&source);
    match expected {
        Err(code) => {
            let Err(LoadError::Rejected(error)) = loaded else {
                panic!("expected a checker rejection ({code}) for {text}");
            };
            assert!(error.causes().any(|d| d.code == code), "{text}\n{}", error.render(&source));
        }
        Ok(answer) => {
            let program = loaded.unwrap_or_else(|e| panic!("{text}\n{e:?}"));
            let value = program.call("main", &[]).unwrap_or_else(|e| panic!("{text}\n{e:?}"));
            assert_eq!(value.to_string(), answer, "{text}");
        }
    }
}

// §6.4.1: each alternative can be capture-free *itself* and still differ in
// how often it calls a parameter or what its result keeps. Indexing a list
// makes the individual callable's contract unknown to the capture analysis.
#[test]
fn a_join_must_justify_the_contract_on_every_path() {
    for (binding, safe) in [
        ("mut run = first\nrun = second", false),
        ("let run = false ? { first } ?? { [second][0] }", false),
        ("let run = true ? { [second][0] } ?? { first }", false),
        ("mut run = first\nrun = first", true),
        ("let run = true ? { first } ?? { first }", true),
        ("let run = select()", true),
    ] {
        check(
            &format!(
                r#"
effect Choose = Value -> Int
fn first(f) {{ f() }}
fn second(f) {{ f() + f() }}
fn select() {{
    let pick = false ? {{ return first }} ?? {{ first }}
    return pick
}}
impl handler() for Choose {{
    Value, k => {{
        {binding}
        run(fn {{ k(10) }})
    }}
}}
fn main() -> Int {{ Choose.Value given handler }}
"#
            ),
            if safe { Ok("10") } else { Err(codes::AFFINE) },
        );
        check(
            &format!(
                r#"
effect Read<T> = Get -> T
impl number() for Read<Int> {{ Get => 42 }}
fn first(f) {{ fn {{ 0 }} }}
fn second(f) {{ f }}
fn select() {{
    let pick = false ? {{ return first }} ?? {{ first }}
    return pick
}}
fn main() -> Int {{
    {binding}
    let result = run(fn {{ reader.Get }}) given number() as reader
    result()
}}
"#
            ),
            if safe { Ok("0") } else { Err(codes::CAPTURE) },
        );
    }
}

#[test]
fn a_captured_cell_can_change_between_closure_creation_and_use() {
    // A snapshot still runs once. Reading the cell later can run twice (§7).
    for (callee, expected) in [("snapshot", Ok("10")), ("run", Err(codes::AFFINE))] {
        check(
            &format!(
                r#"
effect Choose = Value -> Int
fn once(f) {{ f() }}
fn twice(f) {{ f() + f() }}
impl handler() for Choose {{
    Value, k => {{
        mut run = once
        let snapshot = run
        let later = fn {{ {callee}(fn {{ k(10) }}) }}
        run = twice
        later()
    }}
}}
fn main() -> Int {{ Choose.Value given handler }}
"#
            ),
            expected,
        );
    }
}

#[test]
fn completion_preserves_stored_requirements_and_constructor_context() {
    // §5.6.1, §8.3.2: each spelling constructs the same value. Evidence
    // comes from the site of invocation, even with a nearer Read<String>.
    let program = |tail: &str, call: &str| {
        format!(
            r#"
effect Read<T> = Get -> T
impl number(n: Int) for Read<Int> {{ Get => n }}
impl text() for Read<String> {{ Get => "hello" }}
error Bad
type Other = | Missing(fn() -> Int requires Read<Int>)
fn make() -> Result<(fn() -> Int requires Read<Int>)?, Bad> requires {{}} {{
    let work = fn -> Int requires Read<Int> {{ Read.Get + 1 }}
    {tail}
}}
fn main() -> (Int, Int) requires {{}} {{
    match make() {{
        Ok(Some(f)) => ({call}, f() given number(8))
        _ => (0, 0)
    }}
}}
"#
        )
    };
    let supplied = "(f() given text()) given number(41)";
    for tail in ["work", "Some(work)", "Ok(Some(work))", ".Ok(.Some(work))"] {
        check(&program(tail, supplied), Ok("(42, 9)"));
        check(&program(tail, "f() given text()"), Err(codes::REQUIREMENTS));
    }
    // No insertion inside an existing Ok and no fallback to the wrong family.
    for tail in ["Ok(work)", ".Ok(work)"] {
        check(&program(tail, supplied), Err(codes::TYPE_MISMATCH));
    }
    check(&program(".Ok(.Missing(work))", supplied), Err(codes::UNKNOWN_NAME));
}

#[test]
fn tail_recursion_inside_one_handler_keeps_both_resumptions() {
    // §3.1 bounds the recursive calls. Each fresh continuation must still
    // return to its own pending addition (§12.4).
    let source = Source::new(
        "tail.telos",
        r#"
effect Choose = Value -> Int
impl add_one() for Choose {
    Value, k => {
        let answer = k(10)
        answer + 1
    }
}
fn down(n: Int) -> Int requires Choose {
    n == 0 ? { Choose.Value + Choose.Value } ?? { down(n - 1) }
}
fn main() -> Int { down(10000) given add_one }
"#,
    )
    .expect("source");
    let program = load(&source).expect("loads");
    let limits = Limits { max_frames: 32, ..Limits::default() };
    let mut run = program.start_with("main", &[], &[], limits).expect("starts");
    let Progress::Done(value) = run.step(u64::MAX).expect("runs") else { panic!("expected value") };
    assert_eq!(value.to_string(), "22");
}
