//! The bytecode optimizer: the optimized fast path against the unoptimized one
//! ([`Program::unoptimized`]) and the reference tree walker ([`Program::reference`]),
//! on programs shaped for each pass. Same results, defects (with spans), host
//! requests and cancellations, for every collection policy and step budget; the
//! same frame limit as the unoptimized fast path; and a budget that still pauses
//! every loop.

use telos_core::Source;
use telos_runtime::value::{Value, format_value};
use telos_runtime::{Collection, Limits, Program, Step};

fn program(text: &str) -> Program {
    let source = Source::new("case", text).expect("small");
    let ast = telos_syntax::parse(&source).unwrap_or_else(|d| panic!("{text}\n  {}", d.message));
    telos_check::prepare(&ast)
        .and_then(|c| Program::load_checked(&c))
        .unwrap_or_else(|d| panic!("{text}\n  {}", d.message))
}

/// Everything a host sees of a run, as `fast_path.rs` records it.
fn trace(
    p: &Program,
    entry: &str,
    args: &[Value],
    limits: Limits,
    budget: u64,
    cancel_at: Option<usize>,
) -> Vec<String> {
    let mut seen = Vec::new();
    let mut run = match p.start_with(entry, args.to_vec(), limits) {
        Ok(run) => run,
        Err(d) => return vec![format!("start: {} {}", d.code, d.message)],
    };
    let mut requests = 0;
    loop {
        match run.step(budget) {
            Step::Paused => {}
            Step::Done(v) => {
                seen.push(format!("done {}", format_value(&v)));
                return seen;
            }
            Step::Failed(d) => {
                seen.push(format!("failed {} {} {:?}", d.code, d.message, d.span));
                return seen;
            }
            Step::Cancelled => {
                seen.push("cancelled".into());
                return seen;
            }
            Step::Suspended { token, request } => {
                let args: Vec<String> = request.args.iter().map(format_value).collect();
                seen.push(format!("{}.{}({})", request.effect, request.op, args.join(", ")));
                if Some(requests) == cancel_at {
                    run.cancel(token).expect("cancels");
                    requests += 1;
                    continue;
                }
                requests += 1;
                let answer = match request.args.first() {
                    Some(Value::Int(n)) => Value::Int(n.add(&telos_runtime::int::Int::from(1))),
                    _ => Value::Unit,
                };
                if let Err(d) = run.complete(token, answer) {
                    seen.push(format!("complete: {} {}", d.code, d.message));
                    return seen;
                }
            }
        }
    }
}

/// The steps a run of `main` takes (a budget of one step at a time).
fn steps(p: &Program, args: &[Value]) -> usize {
    let mut run = p.start_with("main", args.to_vec(), Limits::default()).expect("starts");
    let mut n = 0;
    loop {
        match run.step(1) {
            Step::Paused => n += 1,
            Step::Done(_) | Step::Failed(_) | Step::Cancelled => return n,
            Step::Suspended { token, .. } => {
                run.complete(token, Value::Unit).expect("completes");
            }
        }
    }
}

/// The optimized program agrees with the unoptimized fast path and the reference
/// on `main(args)` under every policy, a few budgets and cancellations.
fn agree(p: &Program, args: &[Value], what: &str) {
    let reference = p.reference();
    let plain = p.unoptimized();
    let expected = trace(&reference, "main", args, Limits::default(), 10_000, None);
    for collection in [Collection::Adaptive, Collection::EverySafePoint, Collection::Never] {
        let limits = Limits { collection, ..Limits::default() };
        for budget in [1, 7, 10_000, u64::MAX] {
            let got = trace(p, "main", args, limits, budget, None);
            assert_eq!(got, expected, "{what}: {collection:?}, budget {budget}");
            let unopt = trace(&plain, "main", args, limits, budget, None);
            assert_eq!(got, unopt, "{what} (unoptimized): {collection:?}, budget {budget}");
        }
    }
    let requests = expected.len() - 1;
    for at in [0, requests / 2] {
        if requests == 0 {
            break;
        }
        let want = trace(&reference, "main", args, Limits::default(), 1000, Some(at));
        let got = trace(p, "main", args, Limits::default(), 1000, Some(at));
        assert_eq!(got, want, "{what}: cancelled at request {at}");
    }
}

#[test]
fn constant_folding_agrees() {
    let cases: &[&str] = &[
        "fn main() { let a = 6\n let b = 7\n a * b + (a - b) }",
        "fn main() { let a = 5\n (a / 2, a % 3, -a, a < 6, a == 5, a != 5, a >= 6) }",
        // Folds that would fail or overflow are left to run: the same defect, span
        // and promotion.
        "fn main() { let z = 0\n 10 / z }",
        "fn main() { let z = 0\n 10 % z }",
        "fn main() { let a = 9223372036854775807\n a + 1 }",
        "fn main() { let a = 4611686018427387904\n (a * 2, a * 4, 0 - a - a - a) }",
        "fn main() { let a = -9223372036854775807 - 1\n (-a, a / -1) }",
        "fn main() { let x = true\n x + 1 }",
        "fn main() { let x = 1\n x ? { 1 } ?? { 2 } }",
        "fn main() { let x = 1\n x && true }",
        // Constant branches and loops.
        "fn main() { let x = 3\n x < 5 ? { 1 } ?? { 2 } }",
        "fn main() { let x = 3\n x > 5 ? { 1 } ?? { 2 } }",
        "fn main() { mut i = 10\n while i < 5 { i = i + 1 }\n i }",
        "fn main() { mut i = 0\n while i < 5 { i = i + 1 }\n i }",
        "fn main() { let t = true\n let f = false\n (t && f, t || f, f || t, f && t) }",
        "fn main() { let n = 1000\n mut i = 0\n mut s = 0\n while i < n { s = s + i * 2\n i = i + 1 }\n s }",
        // Constant tuples, lists and records, and a constant list changed in place.
        "fn main() { let t = (1, 2)\n let (a, b) = t\n a + b }",
        "fn main() { let r = { x: 1, y: 2 }\n r.x + r.y }",
        "fn main() { let r = { x: 1, x: 2 }\n r.x }",
        "fn main() { let xs = [1, 2, 3]\n xs[1] }",
        "fn main() { mut t = 0\n for i in 0..3 { mut xs = [1, 2]\n xs[0] = xs[0] + i\n t = t + xs[0] }\n t }",
        "fn main() { mut t = 0\n for i in 0..3 { mut r = { a: 1, b: 2 }\n r.a = r.a + i\n t = t * 10 + r.a }\n t }",
        // Dead values and closures.
        "fn main() { let unused = (1, 2)\n let f = fn { 1 }\n let g = [1, unused]\n 3 }",
    ];
    for source in cases {
        agree(&program(source), &[], source);
    }
}

#[test]
fn inlined_leaves_agree() {
    let cases: &[&str] = &[
        "fn sq(x: Int) -> Int { x * x }\nfn main() -> Int { mut t = 0\n for i in 0..10 { t = t + sq(i) }\n t }",
        "fn clamp(x: Int) -> Int { x < 0 ? { 0 } ?? { x > 10 ? { 10 } ?? { x } } }\nfn main() -> (Int, Int, Int) { (clamp(-3), clamp(4), clamp(40)) }",
        // A defect inside an inlined call keeps the callee's span.
        "fn half(x: Int) -> Int { 10 / x }\nfn main() -> Int { half(5) + half(0) }",
        // Promotion past `i64` inside an inlined call.
        "fn sq(x: Int) -> Int { x * x }\nfn main() -> Int { sq(3037000500) + sq(sq(3037000500)) }",
        // In tail position, and with constant arguments folded through.
        "fn sq(x: Int) -> Int { x * x }\nfn f(n: Int) -> Int { sq(n + 1) }\nfn main() -> Int { f(3) + sq(4) }",
        "fn both(a: Bool, b: Bool) -> Bool { a && b }\nfn main() -> (Bool, Bool) { (both(true, false), both(true, true)) }",
        "fn pick(c: Bool, a: Int, b: Int) -> Int { c ? { a } ?? { b } }\nfn main() -> Int { pick(true, 1, 2) + pick(false, 10, 20) }",
        // Calls with requests between inlined ones.
        "effect Log =\n    | Ev(n: Int) -> Int\nfn sq(x: Int) -> Int { x * x }\nfn main() -> Int requires Log { mut t = 0\n for i in 0..4 { t = t + sq(Log.Ev(i)) }\n t }",
    ];
    for source in cases {
        agree(&program(source), &[], source);
    }
}

#[test]
fn self_tail_calls_agree() {
    let cases: &[&str] = &[
        "fn sum(n: Int, acc: Int) -> Int { n == 0 ? { acc } ?? { sum(n - 1, acc + n) } }\nfn main() -> Int { sum(1000, 0) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn count(n: Int, t: Int) -> Int requires Log { n == 0 ? { t } ?? { count(n - 1, t + Log.Ev(n)) } }\nfn main() -> Int requires Log { count(6, 0) }",
        "fn down(n: Int) -> Int { n == 0 ? { 1 / n } ?? { down(n - 1) } }\nfn main() -> Int { down(50) }",
    ];
    for source in cases {
        agree(&program(source), &[], source);
    }
}

/// The deepest `n` for which `main(n)` completes under `max_frames`.
fn deepest(p: &Program, max_frames: usize) -> i64 {
    let (mut lo, mut hi) = (0i64, 4 * max_frames as i64);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let limits = Limits { max_frames, ..Limits::default() };
        let got = trace(p, "main", &[Value::Int(mid.into())], limits, u64::MAX, None);
        if got[0].starts_with("failed frame-limit") {
            hi = mid - 1;
        } else {
            assert!(got[0].starts_with("done"), "{got:?}");
            lo = mid;
        }
    }
    lo
}

#[test]
fn inlining_keeps_the_frame_limit() {
    // The inlined call at the bottom of the recursion still counts its frame.
    let p = program(
        "fn sq(x: Int) -> Int { x * x }\nfn f(n: Int) -> Int { n == 0 ? { sq(2) } ?? { 1 + f(n - 1) } }\nfn main(n: Int) -> Int { f(n) }",
    );
    assert_eq!(deepest(&p, 1000), deepest(&p.unoptimized(), 1000));
}

#[test]
fn self_tail_calls_take_no_frames() {
    let p = program(
        "fn sum(n: Int, acc: Int) -> Int { n == 0 ? { acc } ?? { sum(n - 1, acc + n) } }\nfn main(n: Int) -> Int { sum(n, 0) }",
    );
    let limits = Limits { max_frames: 100, ..Limits::default() };
    let got = trace(&p, "main", &[Value::Int(100_000.into())], limits, 1000, None);
    assert_eq!(got, vec!["done 5000050000".to_string()]);
}

#[test]
fn loops_still_pause_for_the_host() {
    // A constant condition folds away and a self tail call becomes a jump, but each
    // iteration still takes a step, so the host gets control back (and could
    // cancel) however long the loop runs.
    for source in [
        "fn main() -> Int { while true { }\n 0 }",
        "fn spin(n: Int) -> Int { spin(n + 1) }\nfn main() -> Int { spin(0) }",
        "fn main() -> Int { let t = true\n mut i = 0\n while t { i = i + 1 }\n i }",
    ] {
        let p = program(source);
        let mut run = p.start_with("main", vec![], Limits::default()).expect("starts");
        for _ in 0..20 {
            assert!(matches!(run.step(1000), Step::Paused), "{source}");
        }
    }
}

#[test]
fn the_optimizer_saves_steps() {
    let p = program(
        "fn sq(x: Int) -> Int { x * x }\nfn main() -> Int { let k = 3\n mut t = 0\n for i in 0..100 { t = t + sq(i) * k }\n t }",
    );
    let (fast, plain) = (steps(&p, &[]), steps(&p.unoptimized(), &[]));
    assert!(fast < plain, "optimized {fast} steps, unoptimized {plain}");
}
