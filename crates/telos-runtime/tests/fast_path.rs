//! The fast path ([`Program`]'s compiled functions) against the reference tree walker
//! ([`Program::reference`]): the same results, defects, host requests and
//! cancellations, for every collection policy and step budget.

use telos_core::Source;
use telos_runtime::value::{Value, format_value};
use telos_runtime::{Collection, Limits, Program, Step};

fn try_program(text: &str) -> Result<Program, String> {
    let source = Source::new("case", text).expect("small");
    let ast = telos_syntax::parse(&source).map_err(|d| d.message)?;
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).map_err(|d| d.message)
}

fn program(name: &str, text: &str) -> Program {
    let source = Source::new(name, text).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

/// Everything a host sees of a run: requests (with arguments), then the outcome.
/// `cancel_at` cancels the run at that request instead of answering it.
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

fn limits(collection: Collection) -> Limits {
    Limits { collection, ..Limits::default() }
}

/// Both engines agree on `entry` under every policy and a few budgets.
fn agree(p: &Program, entry: &str, args: &[Value], what: &str) {
    let reference = p.reference();
    let expected = trace(&reference, entry, args, Limits::default(), 10_000, None);
    for collection in [Collection::Adaptive, Collection::EverySafePoint, Collection::Never] {
        for budget in [1, 7, 10_000, u64::MAX] {
            if budget < 10 && expected.len() > 50 {
                continue;
            }
            let got = trace(p, entry, args, limits(collection), budget, None);
            assert_eq!(got, expected, "{what}: {collection:?}, budget {budget}");
        }
    }
    // Cancelling at the first and a later request.
    let requests = expected.len() - 1;
    for at in [0, requests / 2] {
        if requests == 0 {
            break;
        }
        let want = trace(&reference, entry, args, Limits::default(), 1000, Some(at));
        let got = trace(p, entry, args, Limits::default(), 1000, Some(at));
        assert_eq!(got, want, "{what}: cancelled at request {at}");
    }
}

#[test]
fn small_programs_agree_with_the_reference() {
    let cases: &[(&str, &str)] = &[
        // Arithmetic, comparisons, short circuits, defects with spans.
        ("fn main() { let x = 3\n (x + 4 * 2 - 1) / 2 % 4 }", "main"),
        ("fn main() { 1 / 0 }", "main"),
        ("fn main() { let x = 1\n x + true }", "main"),
        ("fn main() { true && 1 }", "main"),
        ("fn main() { 1 && true }", "main"),
        ("fn main() { false || 3 }", "main"),
        ("fn main() { let b = 2\n b ? { 1 } ?? { 2 } }", "main"),
        ("fn main() { mut i = 0\n while i { i = i + 1 }\n i }", "main"),
        ("fn main() { -true }", "main"),
        ("fn main() { 9223372036854775807 + 1 }", "main"),
        ("fn main() { (2 < 3, 2 <= 2, 3 > 4, 4 >= 5, 1 == 1, 1 != 2, \"a\" < \"b\") }", "main"),
        // Loops, break values, continue, return from loops.
        (
            "fn main() { mut t = 0\n for x in [1, -2, 3, -4, 5] { x < 0 ? { continue }\n t = t + x }\n t }",
            "main",
        ),
        ("fn main() { mut i = 0\n loop { i = i + 1\n i > 5 ? { break i * 10 } } }", "main"),
        ("fn f() { for x in 1..10 { x > 3 ? { return x } }\n 0 }\nfn main() { f() }", "main"),
        ("fn main() { mut s = 0\n for i in 10..1 { s = s + i }\n s }", "main"),
        ("fn main() { mut s = \"\"\n for c in \"héllo\" { s = \"{c}{s}\" }\n s }", "main"),
        ("fn main() { for x in 3 { x } }", "main"),
        // Patterns, tuples, lists, indexing and places.
        (
            "fn main() { let (a, b) = (1, 2)\n mut xs = [a, b, 3]\n xs[1] = 20\n (xs, xs[2]) }",
            "main",
        ),
        ("fn main() { let xs = [1, 2]\n xs[5] }", "main"),
        (
            "fn main() { mut ps = [(1, 2), (3, 4)]\n mut t = 0\n for (a, b) in ps { t = t + a * b }\n t }",
            "main",
        ),
        // Closures, partial application, recursion and tail calls.
        (
            "fn add(a, b) { a + b }\nfn main() { let inc = add(1, _)\n (inc(2), add(_, 5)(1)) }",
            "main",
        ),
        ("fn mk(n) { fn(x) { x + n } }\nfn main() { let f = mk(10)\n f(5) }", "main"),
        (
            "fn loop_(n, acc) { n == 0 ? { acc } ?? { loop_(n - 1, acc + n) } }\nfn main() { loop_(100000, 0) }",
            "main",
        ),
        ("fn f(n) { n == 0 ? { 0 } ?? { 1 + f(n - 1) } }\nfn main() { f(1000) }", "main"),
        ("fn f(x) { x(1) }\nfn main() { f(3) }", "main"),
        ("fn f(a) { a }\nfn main() { f(1, 2) }", "main"),
        // Errors and Results.
        (
            "error Oops\nfn f(n) { n > 0 ? { Ok(n) } ?? { Err(Oops) } }\nfn main() { (f(1), f(0)) }",
            "main",
        ),
        (
            "error Oops\nfn g(n) { let x = f(n)!\n x + 1 }\nfn f(n) { n > 0 ? { Ok(n) } ?? { Err(Oops) } }\nfn main() { (g(1), g(0)) }",
            "main",
        ),
        ("error Oops\nfn f() { Oops }\nfn main() { f() }", "main"),
        // Strings and interpolation.
        (
            "fn main() { let n = 3\n let sq = n * n\n let t = (n, [n])\n \"n = {n}, sq = {sq}, t = {t}\" }",
            "main",
        ),
        // Mutation through an outer binding, records and match delegate.
        ("fn main() { mut n = 0\n let bump = fn { n = n + 1 }\n bump()\n bump()\n n }", "main"),
        ("fn main() { let p = { x: 1, y: 2 }\n mut q = p\n q.x = 5\n (p.x + q.x, q.y) }", "main"),
        (
            "fn f(o) { match o {\n Some(x) => x\n None => 0\n } }\nfn main() { f(Some(4)) + f(None) }",
            "main",
        ),
    ];
    let mut bad = Vec::new();
    for (source, entry) in cases {
        match try_program(source) {
            Ok(p) => agree(&p, entry, &[], source),
            Err(e) => bad.push(format!("{source}\n  {e}")),
        }
    }
    assert!(bad.is_empty(), "cases that do not load:\n{}", bad.join("\n"));
}

#[test]
fn effects_and_handlers_agree_with_the_reference() {
    let cases: &[&str] = &[
        "effect Ask =\n    | Get -> Int\nfn main() -> Int requires Ask { mut t = 0\n for i in 1..5 { t = t + Ask.Get() * i }\n t }",
        "effect Ask =\n    | Get(n: Int) -> Int\nfn f(n: Int) -> Int requires Ask { n == 0 ? { 0 } ?? { Ask.Get(n) + f(n - 1) } }\nfn main() -> Int requires Ask { f(5) }",
        // Compiled clause bodies: state, explicit resumption in tail position, a
        // loop, a nested request to an outer handler and the host, defects with
        // spans, and `error` values unwinding through the clause.
        "effect Counter =\n    | Next -> Int\nimpl counting(start: Int) for Counter {\n    mut current = start\n    Next => {\n        let v = current\n        current = current + 1\n        v\n    }\n}\nfn drain(n: Int) -> Int requires Counter { mut t = 0\n mut i = 0\n while i < n { t = t + Counter.Next\n i = i + 1 }\n t }\nfn main() -> Int { drain(100) given counting(5) }",
        "effect Emit =\n    | Yield(value: Int) -> Int\nimpl summing() for Emit {\n    mut total = 0\n    Yield(value), k => {\n        mut j = 0\n        while j < value { total = total + j\n j = j + 1 }\n        k(total)\n    }\n}\nfn produce(n: Int) -> Int requires Emit { mut last = 0\n mut i = 0\n while i < n { last = Emit.Yield(i)\n i = i + 1 }\n last }\nfn main() -> Int { produce(300) given summing() }",
        "effect Probe =\n    | Look(value: Int) -> Int\nimpl stop_at(limit: Int) for Probe {\n    Look(value), k => value >= limit ? { value * 100 } ?? { k(value) }\n}\nfn search(n: Int) -> Int requires Probe { mut i = 0\n while i < n { Probe.Look(i)\n i = i + 1 }\n -1 }\nfn main() -> (Int, Int) { (search(50) given stop_at(10), search(5) given stop_at(10)) }",
        "effect Ask =\n    | Get(n: Int) -> Int\neffect Inner =\n    | Twice(n: Int) -> Int\nimpl twice() for Inner {\n    Twice(n) => Ask.Get(n) + Ask.Get(n + 1)\n}\nfn main() -> Int requires Ask { (Inner.Twice(3) + Inner.Twice(10)) given twice() }",
        "effect Div =\n    | By(n: Int) -> Int\nimpl dividing() for Div {\n    By(n) => {\n        let q = 10 / n\n        q\n    }\n}\nfn main() -> Int { (Div.By(5) + Div.By(0)) given dividing() }",
        "error Oops\neffect Try =\n    | Go(n: Int) -> Result<Int, Oops>\nimpl trying() for Try {\n    Go(n) => n > 2 ? { Oops } ?? { Ok(n) }\n}\nfn run(n: Int) -> Result<Int, Oops> requires Try { mut t = 0\n mut i = 0\n while i < n { t = t + Try.Go(i)!\n i = i + 1 }\n Ok(t) }\nfn main() -> (Result<Int, Oops>, Result<Int, Oops>) { (run(3) given trying(), run(5) given trying()) }",
        // `!` in a compiled clause body: `Ok` continues, `Err` unwinds through the
        // clause, also from a match arm, after a resumption and with a host request.
        "error Oops\neffect Try =\n    | Go(n: Int) -> Result<Int, Oops>\nfn check(n: Int) -> Result<Int, Oops> { n > 2 ? { Err(Oops) } ?? { Ok(n * 10) } }\nimpl trying() for Try {\n    Go(n) => {\n        let v = check(n)!\n        Ok(v + 1)\n    }\n}\nfn run(n: Int) -> Result<Int, Oops> requires Try { mut t = 0\n mut i = 0\n while i < n { t = t + Try.Go(i)!\n i = i + 1 }\n Ok(t) }\nfn main() -> (Result<Int, Oops>, Result<Int, Oops>) { (run(3) given trying(), run(5) given trying()) }",
        "error Bad\neffect Parse =\n    | Item(s: Int) -> Result<Int, Bad>\nfn ok(n: Int) -> Result<Int, Bad> { n < 0 ? { Err(Bad) } ?? { Ok(n) } }\nimpl parser() for Parse {\n    Item(s) => match s {\n        0 => Ok(0)\n        n => Ok(ok(n - 5)! * 2)\n    }\n}\nfn all(xs: List<Int>) -> Result<Int, Bad> requires Parse { mut t = 0\n for x in xs { t = t + Parse.Item(x)! }\n Ok(t) }\nfn main() -> (Result<Int, Bad>, Result<Int, Bad>) { (all([0, 6, 9]) given parser(), all([7, 2, 8]) given parser()) }",
        "error Oops\neffect Ask =\n    | Get(n: Int) -> Int\neffect Emit =\n    | Yield(value: Int) -> Result<Int, Oops>\nfn check(n: Int) -> Result<Int, Oops> { n > 40 ? { Err(Oops) } ?? { Ok(n) } }\nimpl relay() for Emit {\n    Yield(value) => {\n        let h = check(Ask.Get(value))!\n        Ok(h * 2)\n    }\n}\nfn produce(n: Int) -> Result<Int, Oops> requires { Emit, Ask } { mut t = 0\n mut i = 0\n while i < n { t = t + Emit.Yield(i * 10)!\n i = i + 1 }\n Ok(t) }\nfn main() -> Result<Int, Oops> requires Ask { produce(8) given relay() }",
    ];
    let mut bad = Vec::new();
    for source in cases {
        match try_program(source) {
            Ok(p) => agree(&p, "main", &[], source),
            Err(e) => bad.push(format!("{source}\n  {e}")),
        }
    }
    assert!(bad.is_empty(), "cases that do not load:\n{}", bad.join("\n"));
}

/// Records, variants, `match`, `??`, `?.` and lambdas, which the register VM compiles
/// itself: values, defects with their spans, evaluation order with effects, tail
/// calls through arms and fallbacks, and loops left from inside arms.
#[test]
fn structured_programs_agree_with_the_reference() {
    let cases: &[&str] = &[
        // Records: construction, spreads (later fields win), reads, defects.
        "fn main() { let p = { x: 1, y: 2 }\n let q = { ..p, x: 10, z: 3 }\n (p.x, q.x, q.y, q.z, { a: p }.a.y) }",
        "fn main() { let p = { x: 1 }\n let q = { x: 0, ..p }\n q.x }",
        "fn spread(v) { { a: 1, ..v } }\nfn main() { spread(5) }",
        "fn get(r) { r.missing }\nfn main() { get({ x: 1 }) }",
        "fn get(r) { r.x }\nfn main() { get(3) }",
        // Optional fields and `??`, also on non-options.
        "fn f(r) { r?.x ?? 0 }\nfn main() { (f(Some({ x: 4 })), f(None), f(Some({ x: Some(7) }))) }",
        "fn f(r) { r?.x }\nfn main() { f(3) }",
        "fn f(o) { o ?? 9 }\nfn main() { (f(Some(1)), f(None)) }",
        "fn f(o) { o ?? 9 }\nfn main() { f(1) }",
        "fn first(o, p, q) { o ?? p ?? q }\nfn main() { (first(None, None, 3), first(None, Some(2), 3)) }",
        // `??` fallbacks and match arms in tail position: proper tail calls.
        "fn count(n, acc) { n == 0 ? { acc } ?? { None ?? count(n - 1, acc + 1) } }\nfn main() { count(200000, 0) }",
        "fn walk(n, acc) { match n {\n 0 => acc\n _ => walk(n - 1, acc + 1)\n } }\nfn main() { walk(200000, 0) }",
        // Match: arm order, guards (with their names), or-patterns, aliases, nested
        // ctor, tuple, record and literal patterns, ranges.
        "fn c(v) { match v {\n (0, _) => \"zero\"\n (n, m) ?> n > m => \"down\"\n (n, m) ?> n == m => \"flat\"\n _ => \"up\"\n } }\nfn main() { (c((0, 1)), c((3, 1)), c((2, 2)), c((1, 2))) }",
        "fn c(v) { match v {\n 1 | 2 | 3 => \"small\"\n 4..9 => \"medium\"\n n => \"big {n}\"\n } }\nfn main() { (c(2), c(7), c(40)) }",
        "fn c(v) { match v {\n Some(Some(x)) as whole => (x, whole)\n Some(None) => (-1, None)\n None => (0, None)\n } }\nfn main() { (c(Some(Some(5))), c(Some(None)), c(None)) }",
        "fn c(v) { match v {\n { kind: \"pt\", x, ..rest } => (x, rest)\n { kind } => (0, { k: kind })\n } }\nfn main() { (c({ kind: \"pt\", x: 3, y: 4 }), c({ kind: \"other\" })) }",
        "type Shape =\n    | Circle(Int)\n    | Rect(Int, Int)\nfn area(s) { match s {\n Circle(r) => 3 * r * r\n Rect(w, h) => w * h\n } }\nfn main() { (area(Circle(2)), area(Rect(3, 4))) }",
        // Defects: no arm covers, a guard that is no Bool, a defect in an arm.
        "error NotFound\nerror Denied\nfn f(r) { match r {\n Err(NotFound) => 1\n Ok(x) => x\n } }\nfn main() { f(Err(Denied)) }",
        "fn f(n) { match n {\n x ?> x => 1\n _ => 2\n } }\nfn main() { f(3) }",
        "fn f(n) { match n {\n x => x / 0\n } }\nfn main() { f(3) }",
        // Matches as values, nested, inside loops left by `break` and `continue`, and
        // assigning `mut` locals from arms.
        "fn main() { mut t = 0\n for x in [Some(1), None, Some(3), Some(-1), Some(5)] {\n match x {\n None => { continue }\n Some(n) ?> n < 0 => { break }\n Some(n) => { t = t + n }\n }\n }\n t }",
        "fn main() { let v = match (1, Some(2)) {\n (a, Some(b)) => match a + b {\n 3 => \"three\"\n _ => \"other\"\n }\n _ => \"none\"\n }\n v }",
        "fn f(n) { for x in 1..10 { match x {\n m ?> m == n => { return m * 100 }\n _ => {}\n } }\n -1 }\nfn main() { (f(4), f(20)) }",
        // Lambdas: capturing arm bindings, loop variables, parameters; churned enough
        // to collect.
        "fn main() { let fs = [Some(1), Some(2)]\n mut out = []\n for o in fs { match o {\n Some(n) => { let g = fn(k) { n * k }\n out = [g(10)] }\n None => {}\n } }\n out }",
        "fn churn(n, acc) { n == 0 ? { acc } ?? { let f = fn(x) { x + n }\n churn(n - 1, f(acc) - n + 1) } }\nfn main() { churn(30000, 0) }",
        "fn compose(f, g) { fn(x) { g(f(x)) } }\nfn main() { let h = compose(fn(x) { x + 1 }, fn(y) { y * 2 })\n (h(3), h(10)) }",
    ];
    let mut bad = Vec::new();
    for source in cases {
        match try_program(source) {
            Ok(p) => {
                agree(&p, "main", &[], source);
                let (compiled, total, _) = p.fast_coverage();
                assert_eq!(compiled, total, "{source}: every function compiles");
            }
            Err(e) => bad.push(format!("{source}\n  {e}")),
        }
    }
    assert!(bad.is_empty(), "cases that do not load:\n{}", bad.join("\n"));
}

/// The same constructs where order is observable: requests made from record
/// entries, `??` operands, scrutinees, guards and arms, and a clause body whose
/// `match` returns through the clause's function (delegated) or not (compiled).
#[test]
fn structured_effects_agree_with_the_reference() {
    let cases: &[&str] = &[
        "effect Ask =\n    | Get(n: Int) -> Int\nfn main() -> Int requires Ask { let r = { a: Ask.Get(1), b: Ask.Get(2), ..{ c: Ask.Get(3) } }\n r.a + r.b + r.c }",
        "effect Ask =\n    | Get(n: Int) -> Int\nfn pick(n: Int) -> Int requires Ask { match Ask.Get(n) {\n x ?> x > Ask.Get(100) => x\n x ?> x == Ask.Get(x) - 1 => -x\n _ => Ask.Get(0)\n } }\nfn main() -> Int requires Ask { pick(1) + pick(200) }",
        "effect Ask =\n    | Get(n: Int) -> Int\nfn opt(n: Int) -> Int? requires Ask { Ask.Get(n) > 3 ? { Some(n) } ?? { None } }\nfn main() -> Int requires Ask { (opt(5) ?? Ask.Get(50)) + (opt(1) ?? Ask.Get(60)) }",
        "effect Classify =\n    | Of(n: Int) -> String\nimpl classes() for Classify {\n    Of(n) => match n {\n        0 => \"zero\"\n        m ?> m < 0 => \"negative\"\n        _ => \"positive\"\n    }\n}\nfn main() -> (String, String, String) { (Classify.Of(0), Classify.Of(-3), Classify.Of(9)) given classes() }",
    ];
    let mut bad = Vec::new();
    for source in cases {
        match try_program(source) {
            Ok(p) => agree(&p, "main", &[], source),
            Err(e) => bad.push(format!("{source}\n  {e}")),
        }
    }
    assert!(bad.is_empty(), "cases that do not load:\n{}", bad.join("\n"));
}

#[test]
fn specialized_instructions_agree_with_the_reference() {
    // Rotated `while` loops (a test before the first iteration, then at the
    // bottom), the inline small-`Int` arithmetic and comparisons with their
    // out-of-line promotion and defects, linked direct calls and field reads
    // checked at a remembered position.
    let cases: &[&str] = &[
        // Rotated loops: no iteration, `continue` to the bottom test, `break`
        // values, nested loops, and an operand that changes type or size mid-loop.
        "fn main() { mut i = 5\n while i < 3 { i = i + 1 }\n i }",
        "fn main() { mut i = 0\n mut t = 0\n while i < 10 { i = i + 1\n i % 3 == 0 ? { continue }\n t = t + i }\n (i, t) }",
        "fn main() { mut i = 0\n while i < 10 { i = i + 1\n i == 4 ? { break } }\n i }",
        "fn main() { mut i = 0\n mut t = 0\n while i < 4 { mut j = i\n while j > 0 { t = t + j\n j = j - 1 }\n i = i + 1 }\n t }",
        "fn main() { mut i = 0\n mut x = 1\n while i < 3 { i = i + 1\n i == 2 ? { x = \"s\" } }\n x }",
        "fn main() { mut i = 0\n while i < 3 { i = i == 1 ? { \"one\" } ?? { i + 1 } }\n i }",
        "fn main() { mut i = 9223372036854775805\n mut n = 0\n while i < 9223372036854775809 { i = i + 1\n n = n + 1 }\n (i, n) }",
        "fn main() { mut i = 0.5\n while i < 3 { i = i + 1 }\n i }",
        "fn main() { mut i = 0\n while i != 3 { i = i + 1 }\n mut j = 10\n while j >= 3 { j = j - 2 }\n (i, j) }",
        "fn main() { mut i = 0\n while i < true { i = i + 1 }\n i }",
        "fn main() { mut fs = [fn { 0 }, fn { 0 }, fn { 0 }]\n mut i = 0\n while i < 3 { let k = i * 2\n fs[i] = fn { k }\n i = i + 1 }\n (fs[0](), fs[1](), fs[2]()) }",
        // Arithmetic at the edges of the inline case: promotion, `i64::MIN`,
        // division and remainder by zero and of negatives, floats and type errors.
        "fn main() { mut x = 9223372036854775800\n mut i = 0\n while i < 20 { x = x + 1\n i = i + 1 }\n (x, x - 30, x * 2) }",
        "fn main() { let m = -9223372036854775807 - 1\n (m - 1, m * -1, m / -1, m % -1, -m) }",
        "fn main() { let a = 3037000500\n (a * a, a * -a, 4611686018427387904 * 2) }",
        "fn main() { let x = 7\n (x / 2, -x / 2, x % -3, -x % 3, x / -2) }",
        "fn main() { let x = 7\n x % 0 }",
        "fn main() { let x = 7\n let z = 0\n x / z }",
        "fn main() { let x = 7\n x + 1.5 }",
        "fn main() { let x = 2.5\n (x + 1.0, x * 2.0, x - 1.0, x < 3.0, x == 2.5) }",
        "fn main() { let x = \"a\"\n x - 1 }",
        "fn main() { let x = \"a\"\n x < 1 }",
        "fn main() { let big = 99999999999999999999\n (big + 1, big - big, big < 1, big > 1, big == big, big % 7) }",
        // Known calls: recursion, mutual tail recursion, arity defects, a local
        // shadowing a global, error results and fallible callees, deep tails.
        "fn fib(n: Int) -> Int { n < 2 ? { n } ?? { fib(n - 1) + fib(n - 2) } }\nfn main() -> Int { fib(15) }",
        "fn ev(n: Int) -> Bool { n == 0 ? { true } ?? { od(n - 1) } }\nfn od(n: Int) -> Bool { n == 0 ? { false } ?? { ev(n - 1) } }\nfn main() -> (Bool, Bool) { (ev(30001), od(30001)) }",
        "fn s(n: Int, a: Int) -> Int { n == 0 ? { a } ?? { s(n - 1, a + n) } }\nfn main() -> Int { s(200000, 9223372036854775000) }",
        "fn g(a, b) { a + b }\nfn main() { g(1) }",
        "fn g(a) { a }\nfn main() { g(1, 2, 3) }",
        "fn g() { 1 }\nfn main() { let g = fn { 2 }\n g() }",
        "fn g() { 1 }\nfn main() { mut t = 0\n for g in [fn { 3 }] { t = g() }\n t }",
        "error Oops\nfn f(n: Int) -> Result<Int, Oops> { n > 0 ? { Ok(n) } ?? { Oops } }\nfn g(n: Int) -> Result<Int, Oops> { let a = f(n)!\n Ok(a + f(n - 1)!) }\nfn main() -> (Result<Int, Oops>, Result<Int, Oops>) { (g(2), g(1)) }",
        "error Oops\nfn f(n: Int) -> Int { n }\nfn g() { f(Oops) }\nfn main() { g() }",
        "fn f(n: Int) -> Int { n / 0 }\nfn g(n: Int) -> Int { 1 + f(n) }\nfn main() -> Int { g(3) }",
        // Field reads: one shape, shapes that move the field, a missing field, a
        // non-record, a nested read and an update between reads.
        "fn n(p) { p.x + p.y }\nfn main() { mut t = 0\n mut i = 0\n while i < 5 { t = t + n({ x: i, y: 1 })\n i = i + 1 }\n t }",
        "fn x(p) { p.x }\nfn main() { (x({ x: 1 }), x({ a: 0, x: 2 }), x({ a: 0, b: 0, x: 3, z: 9 }), x({ x: 4, y: 5 })) }",
        "fn x(p) { p.x }\nfn main() { (x({ x: 1 }), x({ y: 2 })) }",
        "fn x(p) { p.x }\nfn main() { (x({ x: 1 }), x(3)) }",
        "fn main() { let p = { a: { b: { c: 7 } } }\n p.a.b.c }",
        "fn main() { mut p = { x: 1, y: 2 }\n let a = p.y\n p.y = 20\n (a, p.y, p.x) }",
        "fn main() { let p = { x: [1, 2], y: \"s\" }\n (p.x, p.y, p.x[1]) }",
    ];
    let mut bad = Vec::new();
    for source in cases {
        match try_program(source) {
            Ok(p) => agree(&p, "main", &[], source),
            Err(e) => bad.push(format!("{source}\n  {e}")),
        }
    }
    assert!(bad.is_empty(), "cases that do not load:\n{}", bad.join("\n"));
}

#[test]
fn frame_limit_is_still_a_defect() {
    let p = program("deep", "fn f(n) { 1 + f(n + 1) }\nfn main() { f(0) }");
    let limits = Limits { max_frames: 1000, ..Limits::default() };
    let got = trace(&p, "main", &[], limits, u64::MAX, None);
    assert!(got[0].starts_with("failed frame-limit"), "{got:?}");
}

#[test]
fn forked_tasks_interleave_as_in_the_reference() {
    // Tasks switch at host requests (not at budget pauses), so the order of the
    // requests below is the scheduling order; small budgets pause mid-loop.
    let source = "effect Log =\n    | Ev(n: Int) -> Int\nfn work(k: Int) -> Int requires Log {\n    mut t = 0\n    mut i = 0\n    while i < 4 {\n        t = t + Log.Ev(k * 10 + i) * k\n        i = i + 1\n    }\n    t\n}\nfn main() -> Int requires Log {\n    Task.scope(fn {\n        let a = Task.Fork(fn { work(1) })\n        let b = Task.Fork(fn { work(2) })\n        work(3) + a.Join + b.Join\n    })\n}";
    let p = program("tasks", source);
    assert!(p.fast_coverage().0 > 0, "work is compiled");
    agree(&p, "main", &[], source);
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
fn the_frame_limit_bounds_both_engines() {
    // A compiled non-tail call takes one frame where the tree walker takes two, so
    // the same limit admits deeper recursion on the fast path, still bounded by it.
    let p = program(
        "deep",
        "fn f(n: Int) -> Int { n == 0 ? { 0 } ?? { 1 + f(n - 1) } }\nfn main(n: Int) -> Int { f(n) }",
    );
    let (reference, fast) = (deepest(&p.reference(), 1000), deepest(&p, 1000));
    assert!((490..=500).contains(&reference), "reference {reference}");
    assert!(reference <= fast && fast < 1000, "fast {fast}");
}

#[test]
fn review_probes_agree_with_the_reference() {
    // Representative probes of the telos-179 review: closures in loops, `bracket`
    // with compiled bodies, recursion with requests, multi-shot and one-shot
    // continuations, nested and aborting handlers, and forked tasks.
    let cases: &[&str] = &[
        "fn main() { mut fs = [fn { 0 }, fn { 0 }, fn { 0 }]\n for i in 0..2 { fs[i] = fn { i } }\n (fs[0](), fs[1](), fs[2]()) }",
        "fn main() { mut n = 0\n mut fs = [fn { 0 }, fn { 0 }]\n for i in 0..1 { n = n + 1\n fs[i] = fn { n } }\n n = 100\n (fs[0](), fs[1]()) }",
        "fn main() { mut fs = [fn { 0 }, fn { 0 }]\n mut i = 0\n while i < 2 { let j = i\n fs[i] = fn { j }\n i = i + 1 }\n (fs[0](), fs[1]()) }",
        "fn main() { mut fs = [fn { 0 }, fn { 0 }]\n mut i = 0\n while i < 2 { mut j = i\n fs[i] = fn { j = j + 10\n j }\n i = i + 1 }\n (fs[0](), fs[0](), fs[1]()) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn main() -> Int requires Log { bracket(fn { Log.Ev(1) }, fn(_) { Log.Ev(2) }, fn(a) { mut t = a\n for i in 1..3 { t = t + Log.Ev(i * 10) }\n t }) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn body(a: Int) -> Int requires Log { mut t = a\n for i in 1..3 { t = t + Log.Ev(i * 10) }\n t }\nfn main() -> Int requires Log { bracket(fn { Log.Ev(1) }, fn(_) { Log.Ev(2) }, body) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn body(a: Int) -> Int requires Log { mut t = a\n for i in 1..3 { t = t + Log.Ev(i * 10) }\n t / 0 }\nfn main() -> Int requires Log { bracket(fn { Log.Ev(1) }, fn(_) { Log.Ev(2) }, body) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn f(n: Int) -> Int requires Log { n == 0 ? { Log.Ev(0) } ?? { f(n - 1) + Log.Ev(n) } }\nfn main() -> Int requires Log { f(30) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn f(n: Int) -> Int requires Log { n == 0 ? { Log.Ev(0) } ?? { Log.Ev(n)\n f(n - 1) } }\nfn main() -> Int requires Log { f(30) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nimpl twice() for Log {\n    Ev(n), k => k(n) + k(n + 1)\n}\nfn f() -> Int requires Log { mut t = 0\n for i in 1..2 { t = t + Log.Ev(i) }\n t }\nfn main() -> Int { f() given twice() }",
        "effect Log =\n    | Ev(n: Int) -> Int\nimpl once() for Log {\n    Ev(n), k => { let a = k(n)\n a + k(n) }\n}\nfn f() -> Int requires Log { Log.Ev(1) + 1 }\nfn main() -> Int { f() given once() }",
        "effect Log =\n    | Ev(n: Int) -> Int\nimpl outer() for Log {\n    Ev(n), k => k(n * 2)\n}\nimpl inner() for Log {\n    Ev(n) => n + 1000\n}\nfn f() -> Int requires Log { mut t = 0\n for i in 1..3 { t = t + Log.Ev(i) }\n t }\nfn main() -> Int { (f() given inner()) given outer() }",
        "effect Log =\n    | Ev(n: Int) -> Int\nimpl esc() for Log {\n    Ev(n), k => n > 2 ? { n } ?? { k(n) }\n}\nfn f() -> Int requires Log { mut i = 0\n loop { i = i + 1\n Log.Ev(i) } }\nfn main() -> Int { f() given esc() }",
        "effect Log =\n    | Ev(n: Int) -> Int\nimpl esc() for Log {\n    Ev(n), k => n > 2 ? { n } ?? { k(n) }\n}\nfn f() -> Int requires Log { bracket(fn { 0 }, fn(_) { Log.Ev(100) }, fn(_) { mut i = 0\n loop { i = i + 1\n Log.Ev(i) } }) }\nfn main() -> Int requires Log { f() given esc() }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn g(n: Int) -> Int requires Log { mut t = 0\n mut i = 0\n while i < n { t = t + Log.Ev(i)\n i = i + 1 }\n t }\nfn main() -> Int requires Log { Task.scope(fn { let a = Task.Fork(fn { g(3) })\n g(2) + a.Join }) }",
        "effect Log =\n    | Ev(n: Int) -> Int\nfn g(n: Int) -> Int requires Log { mut t = 0\n mut i = 0\n while i < n { t = t + Log.Ev(i)\n i = i + 1 }\n t / 0 }\nfn main() -> Int requires Log { Task.scope(fn { let a = Task.Fork(fn { g(3) })\n g(5) + a.Join }) }",
    ];
    for source in cases {
        let p = try_program(source).unwrap_or_else(|e| panic!("{source}\n  {e}"));
        agree(&p, "main", &[], source);
    }
}

/// The fast path gives the reference's trace for `main(n)` under `limits` with each
/// collection policy, a few budgets, and when cancelled at a request. It keeps
/// locals in registers, not heap scopes, so it may complete where the reference
/// runs out of scopes (then with the trace of an unlimited run), never the reverse.
fn agree_limited(p: &Program, n: i64, limits: Limits, what: &str) -> Vec<String> {
    let args = [Value::Int(n.into())];
    let reference = p.reference();
    let same = |got: &[String], want: &[String], unlimited: &[String]| {
        got == want
            || (want.last().is_some_and(|l| l.starts_with("failed heap-limit")) && got == unlimited)
    };
    let mut first = None;
    for collection in [Collection::Adaptive, Collection::EverySafePoint, Collection::Never] {
        let limited = Limits { collection, ..limits };
        let unlimited = Limits { collection, ..Limits::default() };
        let want = trace(&reference, "main", &args, limited, u64::MAX, None);
        let free = trace(&reference, "main", &args, unlimited, u64::MAX, None);
        for budget in [7, 10_000, u64::MAX] {
            let got = trace(p, "main", &args, limited, budget, None);
            assert!(
                same(&got, &want, &free),
                "{what} n={n}: {collection:?}, budget {budget}\n  fast {got:?}\n  reference {want:?}"
            );
        }
        let requests = free.len() - 1;
        for at in [0, requests / 2] {
            if requests == 0 {
                break;
            }
            let want = trace(&reference, "main", &args, limited, 1000, Some(at));
            let free = trace(&reference, "main", &args, unlimited, 1000, Some(at));
            let got = trace(p, "main", &args, limited, 1000, Some(at));
            assert!(
                same(&got, &want, &free),
                "{what} n={n}: {collection:?}, cancelled at {at}\n  fast {got:?}\n  reference {want:?}"
            );
        }
        first.get_or_insert(want);
    }
    first.unwrap_or_default()
}

#[test]
fn dead_registers_keep_no_scopes_alive() {
    // A register whose value is dead (here a closure called before a non-tail
    // call) must not keep its scope alive while the frame waits: under a low
    // `max_scopes` the reference completes these runs, so the fast path must too.
    // Live values (`g` called after the call, or across a host request) must
    // survive every collection.
    let low = Limits { max_scopes: 200, max_frames: 1_000_000, ..Limits::default() };
    let cases: &[(&str, &str)] = &[
        (
            "dead closure before the call",
            "fn f(n: Int, xs: List<Int>) -> Int { n == 0 ? { 0 } ?? { let g = fn { n }\n g() + f(n - 1, xs) } }\nfn main(n: Int) -> Int { f(n, [1]) }",
        ),
        (
            "two dead closures and a dead list",
            "fn f(n: Int) -> Int { n == 0 ? { 0 } ?? { let g = fn { n }\n let h = fn { n + 1 }\n let fs = [g, h]\n let a = fs[0]() + h()\n a + f(n - 1) } }\nfn main(n: Int) -> Int { f(n) }",
        ),
        (
            "dead closure in a loop body around a call",
            "fn f(n: Int) -> Int { n == 0 ? { 0 } ?? { mut t = 0\n for i in 0..2 { let g = fn { i + n }\n t = t + g() }\n t + f(n - 1) } }\nfn main(n: Int) -> Int { f(n) }",
        ),
        (
            "dead closure before a delegated call (fallback)",
            "fn slow(n: Int) -> Int { match n {\n 0 => 0\n _ => n\n } }\nfn f(n: Int) -> Int { n == 0 ? { 0 } ?? { let g = fn { n }\n g() + slow(n) + f(n - 1) } }\nfn main(n: Int) -> Int { f(n) }",
        ),
    ];
    for (what, source) in cases {
        let p = program(what, source);
        assert!(p.fast_coverage().0 > 0, "{what}: compiled");
        for n in [50, 500, 2000] {
            let got = agree_limited(&p, n, low, what);
            assert!(got[0].starts_with("done"), "{what} n={n}: {got:?}");
        }
    }
}

#[test]
fn live_registers_survive_suspension_and_collection() {
    // Closures and values that are still needed after a call or a host request
    // stay roots of the parked frame, under every policy and a low scope limit.
    let low = Limits { max_scopes: 400, max_frames: 1_000_000, ..Limits::default() };
    let cases: &[(&str, &str)] = &[
        (
            "closure used after the recursive call",
            "fn f(n: Int) -> Int { n == 0 ? { 0 } ?? { let g = fn { n * 2 }\n let r = f(n - 1)\n r + g() } }\nfn main(n: Int) -> Int { f(n) }",
        ),
        (
            "closure used after a host request",
            "effect Ask =\n    | Get(n: Int) -> Int\nfn f(n: Int) -> Int requires Ask { n == 0 ? { Ask.Get(0) } ?? { let g = fn { n }\n let a = Ask.Get(n)\n let b = f(n - 1)\n a + b + g() } }\nfn main(n: Int) -> Int requires Ask { f(n) }",
        ),
        (
            "dead closure before a request, live one after",
            "effect Ask =\n    | Get(n: Int) -> Int\nfn f(n: Int) -> Int requires Ask { n == 0 ? { 0 } ?? { let dead = fn { n }\n let live = fn { n + 1 }\n let a = dead() + Ask.Get(n)\n a + f(n - 1) + live() } }\nfn main(n: Int) -> Int requires Ask { f(n) }",
        ),
        (
            "for loop state across calls",
            "fn id(x: Int) -> Int { x }\nfn main(n: Int) -> Int { mut t = 0\n for i in 0..n { let g = fn { i }\n t = t + id(g()) + id(i) }\n t }",
        ),
    ];
    for (what, source) in cases {
        let p = program(what, source);
        assert!(p.fast_coverage().0 > 0, "{what}: compiled");
        for n in [5, 120] {
            let got = agree_limited(&p, n, low, what);
            assert!(got.last().is_some_and(|l| l.starts_with("done")), "{what} n={n}: {got:?}");
        }
    }
}

/// Patterns matched without work lists and with them (alternatives, deep nesting),
/// places updated in place or copied when shared, single-field variants, record
/// construction with repeated names, and structural equality past its recursion
/// depth: the shapes the allocation work (phase 3) changed.
#[test]
fn value_representations_agree_with_the_reference() {
    let cases: &[&str] = &[
        "fn f(v) { match v {\n (1, x) | (x, 1) => x\n (a, b) => a * b\n } }\nfn main() { (f((1, 5)), f((7, 1)), f((3, 4))) }",
        "fn f(v) { match v {\n Some((a, Some(b))) => a + b\n Some((a, None)) => a\n None => 0\n } }\nfn main() { (f(Some((1, Some(2)))), f(Some((3, None))), f(None)) }",
        "fn f(v) { match v {\n { x: 1, y } => y\n { x, y: 2 } => x * 10\n _ => -1\n } }\nfn main() { (f({ x: 1, y: 9 }), f({ x: 4, y: 2 }), f({ x: 0, y: 0 }), f(3)) }",
        "fn f(v) { match v {\n Some(x) as whole => (x, whole)\n None => (0, None)\n } }\nfn main() { (f(Some(2)), f(None)) }",
        "fn f(v) { match v {\n 1..5 => \"low\"\n 7 => \"seven\"\n _ => \"other\"\n } }\nfn g(v) { match v {\n \"s\" => 1\n _ => 0\n } }\nfn main() { (f(3), f(7), f(9), g(\"s\"), g(\"t\")) }",
        "fn f(v) { match v {\n DEEPPAT => x\n _ => 0\n } }\nfn wrap(v, n) { n == 0 ? { v } ?? { wrap(Some(v), n - 1) } }\nfn main() { (f(wrap(1, 40)), f(wrap(1, 39)), f(Some(1))) }",
        "fn main() { let a = DEEPTUP\n let b = DEEPTUP\n (a == b, a != (0, 0), Some(a) == Some(b)) }",
        "fn main() { let p = { x: [1, 2], y: { z: 3 } }\n mut q = p\n q.x[1] = 20\n q.y.z = 30\n mut r = q\n r.y.z = 300\n (p, q, r) }",
        "fn main() { mut xs = [[1, 2], [3, 4]]\n let keep = xs[0]\n xs[0][1] = 9\n mut t = 0\n for i in 0..100 { xs[1][0] = i\n t = t + xs[1][0] }\n (xs, keep, t) }",
        "fn main() { mut r = { f: fn(x) { x + 1 }, n: 1 }\n r.f = fn(x) { x * 2 }\n r.n = r.f(5)\n r.n }",
        "fn main() { let n = 3\n mut r = { a: fn(u) { u }, b: fn(u) { n } }\n r.b = fn(u) { 2 }\n r.a = fn(u) { n + u }\n (r.b(0), r.a(1)) }",
        "fn main() { let r = { b: 2, a: 1, ..{ c: 3, a: 0 } }\n (r, { a: 1, a: 2 }) }",
        "fn main() { (Ok(1), Err(2), Some(3), None, Some(None) == Some(None), Ok(Some(1)) == Ok(Some(1))) }",
    ];
    let mut bad = Vec::new();
    for source in cases {
        // Nested past the depth that pattern matching and equality recurse to.
        let deep_pat = (0..40).fold("x".to_string(), |p, _| format!("Some({p})"));
        let deep_tup = (0..20).fold("1".to_string(), |t, _| format!("({t}, 0)"));
        let source = source.replace("DEEPPAT", &deep_pat).replace("DEEPTUP", &deep_tup);
        match try_program(&source) {
            Ok(p) => agree(&p, "main", &[], &source),
            Err(e) => bad.push(format!("{source}\n  {e}")),
        }
    }
    assert!(bad.is_empty(), "cases that do not load:\n{}", bad.join("\n"));
}
