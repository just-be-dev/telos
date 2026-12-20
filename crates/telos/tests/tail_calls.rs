//! Checked tail calls through the public embedding API.
use telos::{Limits, Progress, load};
use telos_core::Source;

#[test]
fn checked_tail_calls_preserve_optional_completion() {
    let source = Source::new(
        "tail.telos",
        r#"
fn down(n: Int) -> Int {
    if n == 0 { 7 } else { down(n - 1) }
}
fn maybe(n: Int) -> Int? {
    if n < 0 { None } else { down(n) }
}
fn main() { (maybe(10000), maybe(-1)) }
"#,
    )
    .expect("source");
    let program = load(&source).expect("loads");
    let limits = Limits { max_frames: 16, ..Limits::default() };
    let mut run = program.start_with("main", &[], &[], limits).expect("starts");
    let Progress::Done(value) = run.step(u64::MAX).expect("runs") else { panic!("expected value") };
    assert_eq!(value.to_string(), "(Some(7), None)");
}

#[test]
fn checked_calls_through_captured_closures_use_bounded_stack() {
    let source = Source::new(
        "captured.telos",
        r#"
fn apply(f: fn() -> Int) -> Int { f() }
fn walk(n: Int) -> Int {
    if n == 0 { 42 } else { apply(fn() { walk(n - 1) }) }
}
fn main() { walk(10000) }
"#,
    )
    .expect("source");
    let program = load(&source).expect("loads");
    let limits = Limits { max_frames: 16, max_scopes: 256, ..Limits::default() };
    let mut run = program.start_with("main", &[], &[], limits).expect("starts");
    let Progress::Done(value) = run.step(u64::MAX).expect("runs") else { panic!("expected value") };
    assert_eq!(value.to_string(), "42");
}
