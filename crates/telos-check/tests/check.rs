//! Acceptance tests ported from `test/check.test.ts`, adjusted where the canonical spec
//! differs from the prototype (§8.1 raising, §8.3.2 completions).

use telos_check::{CheckReport, LoadPolicy, Status, Target, Wrap, check, load};
use telos_core::Source;

fn source(text: &str) -> Source {
    Source::new("test.telos", text).expect("small")
}

fn report(text: &str) -> (Source, CheckReport) {
    let s = source(text);
    let program = telos_syntax::parse(&s).expect("parses");
    let r = check(&program);
    (s, r)
}

/// `severity[code]@line` for each diagnostic.
fn found(text: &str) -> Vec<String> {
    let (s, r) = report(text);
    r.diagnostics
        .iter()
        .map(|d| {
            let line =
                d.span.map_or_else(|| "?".to_owned(), |sp| s.position(sp.start).line.to_string());
            format!("{}[{}]@{line}", d.severity, d.code)
        })
        .collect()
}

#[track_caller]
fn verified(text: &str) -> CheckReport {
    let (s, r) = report(text);
    let rendered: Vec<String> = r.diagnostics.iter().map(|d| d.render(&s)).collect();
    assert_eq!(r.status, Status::Verified, "{}", rendered.join("\n"));
    r
}

#[track_caller]
fn rejects(text: &str, expected: &[&str]) {
    let (_, r) = report(text);
    assert_eq!(r.status, Status::Rejected, "{text}");
    assert_eq!(found(text), expected, "{text}");
}

// --- accepted programs ----------------------------------------------------------------------

#[test]
fn infers_and_generalizes_top_level_functions() {
    let r = verified(
        "
fn id(x) { x }
fn pair() { (id(1), id(\"a\")) }
fn even(n) { n == 0 ? { true } ?? { odd(n - 1) } }
fn odd(n) { n == 0 ? { false } ?? { even(n - 1) } }
fn apply(f, x) { f(x) }
fn inc() { apply(fn(n) { n + 1 }, 2) }
fn add(a: Int, b: Int) { a + b }
fn piped() { 1 |> add(2, _) }
fn counter() { mut x = 1
    x = x + 1
    let y: Int = x
    y }
",
    );
    assert_eq!(r.types["id"], "fn('a) -> 'a");
    assert_eq!(r.types["pair"], "fn() -> (Int, String)");
    assert_eq!(r.types["even"], "fn(Int) -> Bool");
    assert_eq!(r.types["inc"], "fn() -> Int");
    assert_eq!(r.types["piped"], "fn() -> Int");
    assert_eq!(r.types["counter"], "fn() -> Int");
}

#[test]
fn infers_error_rows_and_checks_them_against_result_declarations() {
    let r = verified(
        "
error A
error B
error NotFound(id: Int)
fn pick(n: Int) { n == 0 ? { A } ?? { n == 1 ? { B } ?? { n } } }
fn handled() { match pick(3) {
    Ok(n) => n
    Err(A) => 0
    Err(B) => 1
} }
fn find(n: Int) -> Result<Int, NotFound> { n > 0 ? { n } ?? { NotFound(n) } }
fn propagate() -> Result<Int, NotFound> { find(1)! + 1 }
fn id_of() { match find(1) { Ok(n) => n
    Err(NotFound(id)) => id } }
fn captured() -> Result<Int, A> { Err(A) }
fn reraise() -> Result<Int, NotFound> { match find(1) { Ok(n) => n
    Err(e) => e } }
",
    );
    assert_eq!(r.types["pick"], "fn(Int) -> Result<Int, A | B>");
    assert_eq!(r.types["handled"], "fn() -> Int");
    assert_eq!(r.types["id_of"], "fn() -> Int");
}

#[test]
fn checks_effects_implementations_resumes_and_live_references() {
    let r = verified(
        "
error Nope
effect Ask =
    | Get -> Int
    | Put(n: Int) -> Unit
    | Try -> Result<Int, Nope>
impl const(n: Int) for Ask {
    Get => n
    Put(_) => ()
    Try => Nope
}
impl twice() for Ask {
    Get, resume => resume(1) + 2
    Put(_), resume => resume(())
    Try, resume => resume(Ok(0))
}
fn use() { Ask.Put(Ask.Get + 1)
    Ask.Get }
fn run() { (use() given const(3), use() given twice()) }
fn aliased() { (a.Get + 1) given const(3) as a }
fn live(a: Ask) { a.Get + 1 }
fn tried() { Ask.Try! given const(1) }
",
    );
    assert_eq!(r.types["use"], "fn() -> Int");
    assert_eq!(r.types["tried"], "fn() -> Result<Int, Nope>");
}

#[test]
fn checks_machine_transitions_and_replies() {
    verified(
        "
effect C =
    | Inc -> Unit
    | Read -> Int
machine counter() for C {
    state = Int
    initial 0
    n, Inc => n + 1
    n, Read => (n, n)
}
machine toggle() {
    effect =
        | Flip
        | Peek -> Bool
    state =
        | Off
        | On
    initial Off
    Off, Flip => On
    On, Flip => Off
    Off, Peek => (Off, false)
    On, Peek => (On, true)
}
fn f() { C.Inc
    C.Read }
fn h() { Toggle.Flip
    Toggle.Peek }
fn g() { (f() given counter(), h() given toggle()) }
",
    );
}

/// A local named like a top-level function is not a use of it: `c` below does not depend
/// on the function `b`, so `b` is checked after `c` has been generalized rather than in one
/// group with it, where `c` would still be monomorphic and its `A` would clash with `b`'s.
#[test]
fn locals_named_like_functions_do_not_join_their_groups() {
    let callee = |shadowing: &str| format!("{shadowing}\nfn b<A>(x: A) -> A {{ c(x) }}");
    for shadowing in [
        // a parameter
        "fn c<A>(b: A) -> A { b }",
        // a `let`, and a `mut` that is read
        "fn c<A>(y: A) -> A { let b = y\n b }",
        "fn c<A>(y: A) -> A { mut b = 0\n b = b + 1\n y }",
        // a lambda parameter
        "fn c<A>(y: A) -> A { let f = fn(b: A) -> A { b }\n f(y) }",
        // a trailing closure's parameter, and a `let` in a zero-argument trailing block
        "fn on<T>(x: T, f: fn(T) -> T) -> T { f(x) }\nfn c<A>(y: A) -> A { on(y) fn(b) { b } }",
        "fn run<T>(f: fn() -> T) -> T { f() }\nfn c<A>(y: A) -> A { run { let b = y\n b } }",
        // a match arm, a `for` binder and a record pattern
        "fn c<A>(y: A) -> A { match Some(y) { Some(b) => b\n None => y } }",
        "fn c<A>(y: A) -> A { mut n = 0\n for b in [1, 2] { n = n + b }\n y }",
        "fn c<A>(y: A) -> A { let { b, v } = { b: 0, v: y }\n b == 0 ? { v } ?? { v } }",
    ] {
        verified(&callee(shadowing));
    }
    verified(
        "
pub effect Ask =
    | Get -> Int

pub impl const() for Ask {
    Get => 1
}

fn c<A>(y: A) -> A { let n = b.Get given const() as b
 y }
fn b<A>(x: A) -> A { c(x) }
",
    );
}

/// Where no local shadows it, a function's name is still a dependency: after a block or
/// lambda that bound it, and in the initializer of the `let` that binds it. Each pair is
/// mutually recursive and checks only as one group.
#[test]
fn functions_named_outside_a_shadowing_scope_stay_dependencies() {
    let odd = "fn odd(n) { n == 0 ? { false } ?? { even(n - 1) } }\nfn main() -> Bool { even(4) }";
    for even in [
        "fn even(n) { let k = { let odd = 0\n odd }\n n == k ? { true } ?? { odd(n - 1) } }",
        "fn even(n) { let f = fn(odd: Int) -> Int { odd }\n n == f(0) ? { true } ?? { odd(n - 1) } }",
        "fn even(n) { let odd = n == 0 ? { true } ?? { odd(n - 1) }\n odd }",
        "fn even(n) { match n { 0 => true\n m => odd(m - 1) } }",
        // after a trailing closure that bound it
        "fn on(x: Int, f: fn(Int) -> Int) -> Int { f(x) }\nfn even(n) { let k = on(0) fn(odd) { odd }\n n == k ? { true } ?? { odd(n - 1) } }",
    ] {
        verified(&format!("{even}\n{odd}"));
    }
    // Shadowing does not hide a real mismatch at the call.
    rejects(
        "fn c<A>(b: A) -> A { b }\nfn b(x: Int) -> String { c(x) }",
        &["error[type-mismatch]@2"],
    );
}

#[test]
fn never_runs_script_code() {
    verified("fn forever(n: Int) -> Int { forever(n + 1) }\nfn main() -> Int { forever(0) }");
}

// --- completions (§8.3.2, §8.3.3) -------------------------------------------------------------

/// Each insertion as `(wrapped text, wrap)`.
fn insertions(text: &str) -> Vec<(String, Wrap, Target)> {
    let (s, r) = report(text);
    assert_ne!(r.status, Status::Rejected, "{:?}", found(text));
    r.elaboration
        .insertions
        .iter()
        .map(|i| (s.slice(i.span).expect("in source").to_owned(), i.wrap, i.target))
        .collect()
}

#[test]
fn declared_results_complete_each_tail() {
    let got = insertions(
        "error A\nfn f(n: Int) -> Result<Int, A> { n == 0 ? { A } ?? { match n { 1 => 10\n _ => n } } }",
    );
    assert_eq!(
        got,
        [("10".into(), Wrap::Ok, Target::Value), ("n".into(), Wrap::Ok, Target::Value)]
    );
    let got = insertions("fn f(n: Int) -> Option<Int> { n == 0 ? { None } ?? { n } }");
    assert_eq!(got, [("n".into(), Wrap::Some, Target::Value)]);
    let got = insertions(
        "error A\nfn f(n: Int) -> Result<Option<Int>, A> { n == 0 ? { None } ?? { n } }",
    );
    assert_eq!(
        got,
        [("None".into(), Wrap::Ok, Target::Value), ("n".into(), Wrap::OkSome, Target::Value)]
    );
    // A result tail passes unchanged, even with a narrower error set.
    let got = insertions(
        "error A\nerror B\nfn g() -> Result<Int, A> { A }\nfn f() -> Result<Int, A | B> { g() }",
    );
    assert_eq!(got, []);
}

/// A machine over one operation `Get` answering `answer`, whose clause body is `body`.
fn reply_machine(answer: &str, body: &str) -> String {
    format!(
        "error A\neffect Q =\n    | Get -> {answer}\nmachine m() for Q {{\n    state = Int\n    initial 0\n    n, Get => {body}\n}}"
    )
}

#[test]
fn machine_replies_are_the_plain_success_payload() {
    // §6.5: the reply is the payload `T` of §8.3.1; the answer's layers are inserted for it.
    let cases = [
        ("Int", "(n, n)", None),
        ("Result<Int, A>", "(n, n)", Some(Wrap::Ok)),
        ("Int?", "(n, n)", Some(Wrap::Some)),
        ("Result<Int?, A>", "(n, n)", Some(Wrap::OkSome)),
        // A payload that is itself a layer beyond the recognized ones is written whole.
        ("Int??", "(n, Some(n))", Some(Wrap::Some)),
        ("Result<Int, A>?", "(n, Ok(n))", Some(Wrap::Some)),
    ];
    for (answer, body, wrap) in cases {
        let got = insertions(&reply_machine(answer, body));
        let expected: Vec<_> =
            wrap.map(|w| (body.to_owned(), w, Target::Reply)).into_iter().collect();
        assert_eq!(got, expected, "{answer}");
    }
    // An already wrapped `Ok(…)` or `Some(…)` is not a reply, nor is `None`.
    for (answer, body) in [
        ("Result<Int, A>", "(n, Ok(n))"),
        ("Int?", "(n, Some(n))"),
        ("Result<Int?, A>", "(n, Ok(Some(n)))"),
        ("Result<Int?, A>", "(n, Some(n))"),
        ("Result<Int?, A>", "(n, None)"),
    ] {
        rejects(&reply_machine(answer, body), &["error[type-mismatch]@7"]);
    }
    let (s, r) = report(&reply_machine("Result<Int, A>", "(n, Ok(n))"));
    assert!(
        r.diagnostics[0].render(&s).contains("must write the reply itself, not Ok(…)"),
        "{}",
        r.diagnostics[0].render(&s)
    );
}

/// A machine `m` for `effect Q = | Step -> {step} | Read -> Int` whose state is
/// `state`, starting at `initial`, with the clause bodies `step` and `read`; `s` binds
/// the state in both.
fn state_machine(step_answer: &str, state: &str, initial: &str, step: &str, read: &str) -> String {
    format!(
        "error Full\ntype Pair<A> = (A, A)\ntype Done = Unit\neffect Q =\n    | Step -> {step_answer}\n    | Read -> Int\nmachine m() for Q {{\n    state = {state}\n    initial {initial}\n    s, Step => {step}\n    s, Read => {read}\n}}"
    )
}

/// Each diagnostic as `code@line: message`.
fn messages(text: &str) -> Vec<String> {
    let (s, r) = report(text);
    r.diagnostics
        .iter()
        .map(|d| {
            let line =
                d.span.map_or_else(|| "?".to_owned(), |sp| s.position(sp.start).line.to_string());
            format!("{}@{line}: {}", d.code, d.message)
        })
        .collect()
}

#[test]
fn a_unit_transition_returns_the_state_whatever_its_shape() {
    // §6.5: the declared success payload decides (§8.3.1), never the value's shape.
    let accepted = [
        // Tuple states of two and three items, nested, and behind an alias.
        ("Unit", "(Int, Int)", "(0, 0)", "(1, 2)", "(s, 0)"),
        ("Unit", "(Int, Bool, Int)", "(0, false, 0)", "(1, true, 2)", "(s, 0)"),
        ("Unit", "((Int, Int), Int)", "((0, 0), 0)", "((1, 2), 3)", "(s, 0)"),
        ("Unit", "Pair<Int>", "(0, 0)", "(1, 2)", "(s, 0)"),
        // A `Unit` payload behind an alias, a result or an option.
        ("Done", "(Int, Int)", "(0, 0)", "(1, 2)", "(s, 0)"),
        ("Result<Unit, Full>", "(Int, Int)", "(0, 0)", "true ? { Full } ?? { (1, 2) }", "(s, 0)"),
        ("Unit?", "(Int, Int)", "(0, 0)", "(1, 2)", "(s, 0)"),
        ("Result<Unit?, Full>", "(Int, Int)", "(0, 0)", "(1, 2)", "(s, 0)"),
        // The state itself, and a tuple the body builds before returning it.
        ("Unit", "(Int, Int)", "(0, 0)", "s", "(s, 0)"),
        ("Unit", "(Int, Int)", "(0, 0)", "{ let next = (1, 2)\n next }", "(s, 0)"),
        // Scalar states keep working.
        ("Unit", "Int", "0", "1", "(s, s)"),
        ("Unit?", "Int", "0", "1", "(s, s)"),
    ];
    for (answer, state, initial, step, read) in accepted {
        let text = state_machine(answer, state, initial, step, read);
        let r = verified(&text);
        assert!(r.elaboration.insertions.is_empty(), "{text}");
    }
    // A tuple reply from a tuple state needs no help either.
    verified(
        "effect Q =\n    | Read -> (Int, Int)\nmachine m() for Q {\n    state = (Int, Int)\n    initial (0, 0)\n    s, Read => (s, s)\n}",
    );
}

#[test]
fn generic_helpers_compute_tuple_states() {
    verified(
        "
type Pair<A> = (A, A)
effect Swap =
    | Flip -> Unit
    | Peek -> Pair<Int>
fn swap<A, B>(p: (A, B)) -> (B, A) {
    match p {
        (a, b) => (b, a)
    }
}
fn same<T>(x: T) -> T { x }
machine swapper() for Swap {
    state = Pair<Int>
    initial (1, 2)
    s, Flip => swap(s)
    s, Peek => same((s, s))
}
fn main() -> Pair<Int> { { Swap.Flip
    Swap.Peek } given swapper() }
",
    );
}

#[test]
fn a_unit_transition_rejects_values_that_are_not_states() {
    let pair =
        "machine@10: m: the Step clause must return the next state, not a pair; Step has no reply";
    let cases: [(&str, &str, &str, &str, &[&str]); 6] = [
        // A scalar state with an accidental reply.
        ("Unit", "Int", "0", "(1, 2)", &[pair]),
        // A tuple state with an accidental reply, also under a result or an option.
        ("Unit", "(Int, Int)", "(0, 0)", "(s, ())", &[pair]),
        ("Result<Unit, Full>", "(Int, Int)", "(0, 0)", "(s, ())", &[pair]),
        ("Unit?", "Pair<Int>", "(0, 0)", "(s, ())", &[pair]),
        // A tuple of the wrong length or with a wrong item is an ordinary mismatch.
        (
            "Unit",
            "(Int, Int)",
            "(0, 0)",
            "(1, 2, 3)",
            &[
                "machine@10: m: the Step clause must return the next state: expected (Int, Int), found (Int, Int, Int)",
            ],
        ),
        (
            "Unit",
            "(Int, Int)",
            "(0, 0)",
            "(1, true)",
            &[
                "machine@10: m: the Step clause must return the next state: expected Int, found Bool (expected (Int, Int), found (Int, Bool))",
            ],
        ),
    ];
    for (answer, state, initial, step, expected) in cases {
        let text = state_machine(answer, state, initial, step, "(s, 0)");
        assert_eq!(messages(&text), expected, "{text}");
    }
}

#[test]
fn a_reply_transition_from_a_tuple_state_needs_the_pair() {
    let cases: [(&str, &[&str]); 3] = [
        // The bare state, although it is a pair, is not `(next state, reply)`.
        ("s", &["machine@11: m: the Read clause must return (next state, reply), got (Int, Int)"]),
        (
            "(s, true)",
            &["type-mismatch@11: m: the Read clause: the reply: expected Int, found Bool"],
        ),
        (
            "((1, 2, 3), 0)",
            &[
                "machine@11: m: the Read clause: the next state: expected (Int, Int), found (Int, Int, Int)",
            ],
        ),
    ];
    for (read, expected) in cases {
        let text = state_machine("Unit", "(Int, Int)", "(0, 0)", "s", read);
        assert_eq!(messages(&text), expected, "{text}");
    }
    // A scalar state keeps its message.
    let text = state_machine("Unit", "Int", "0", "s", "s");
    assert_eq!(
        messages(&text),
        ["machine@11: m: the Read clause must return (next state, reply), got Int"]
    );
}

#[test]
fn inferred_returns_take_the_least_outer_shape() {
    let r = verified("error A\nfn f(n: Int) { n == 0 ? { A } ?? { n } }");
    assert_eq!(r.types["f"], "fn(Int) -> Result<Int, A>");
    let r = verified("fn f(n: Int) { n == 0 ? { None } ?? { n } }");
    assert_eq!(r.types["f"], "fn(Int) -> Int?");
    let r = verified("fn f(n: Int) { n == 0 ? { None } ?? { Some(n) } }");
    assert_eq!(r.types["f"], "fn(Int) -> Int?");
    assert!(r.elaboration.insertions.is_empty());
}

#[test]
fn closures_are_destinations() {
    let r = verified("error A\nfn f() { let g = fn(n: Int) { n == 0 ? { A } ?? { n } }\n g }");
    assert_eq!(r.types["f"], "fn() -> fn(Int) -> Result<Int, A>");
}

// --- rejected programs --------------------------------------------------------------------------

#[test]
fn names_declarations_and_annotations() {
    rejects("fn f() { y }", &["error[unknown-name]@1"]);
    rejects("fn f() { 1 }\nfn f() { 2 }", &["error[duplicate-declaration]@2"]);
    rejects("fn f(x: Foo) { x }", &["error[unknown-type]@1"]);
    rejects("error A\nfn f(x: A) { x }", &["error[error-type-position]@2"]);
    rejects("fn f() -> String { 1 }", &["error[type-mismatch]@1"]);
    rejects("fn f() { let x: String = 1\n x }", &["error[type-mismatch]@1"]);
    rejects("fn f() { let x = 1\n x = 2 }", &["error[immutable-assign]@2"]);
    rejects("fn f() { mut x = 1\n x = \"s\" }", &["error[type-mismatch]@2"]);
}

#[test]
fn operators_conditionals_and_calls() {
    rejects("fn f() { 1 + \"a\" }", &["error[type-mismatch]@1"]);
    rejects("fn f() { -\"a\" }", &["error[type-mismatch]@1"]);
    rejects("fn f() { 1 == \"a\" }", &["error[type-mismatch]@1"]);
    rejects("fn f() { f == f }", &["error[not-comparable]@1"]);
    // The operand type is only known to be a function after the comparison.
    rejects("fn f(a, b) { let r = a == b\n a(1) }", &["error[not-comparable]@1"]);
    verified("fn f(b: Bool) -> Int? { b ? 1 }");
    rejects("fn f(b: Bool) { b ? { 1 } ?? { \"a\" } }", &["error[type-mismatch]@1"]);
    rejects("fn f() { 1 ? { 1 } ?? { 2 } }", &["error[type-mismatch]@1"]);
    rejects("fn g(a, b) { a }\nfn f() { g(1) }", &["error[arity]@2"]);
    rejects("fn f() { 1(2) }", &["error[not-callable]@1"]);
    rejects(
        "fn apply(f, x) { f(x) }\nfn main() { apply(fn(n) { n + 1 }, \"s\") }",
        &["error[type-mismatch]@2"],
    );
}

#[test]
fn errors_results_and_propagation() {
    rejects("error Boom\nfn f() -> Int { Boom }", &["error[no-error-layer]@2"]);
    rejects(
        "error Boom\nerror Bang\nfn f(b: Bool) -> Result<Int, Boom> { b ? { 1 } ?? { Bang } }",
        &["error[undeclared-error]@3"],
    );
    rejects("fn g() { 1! }", &["error[propagate-non-result]@1"]);
    rejects(
        "error Boom\nfn f() -> Result<Int, Boom> { Boom }\nfn g() -> Result<Int, Never> { f()! }",
        &["error[undeclared-error]@3"],
    );
    rejects("fn f() { Err(1) }", &["error[err-operand]@1"]);
    rejects("error N(id: Int)\nfn f() -> Result<Int, N> { N(\"x\") }", &["error[type-mismatch]@2"]);
}

#[test]
fn patterns_and_coverage() {
    rejects(
        "error A\nerror B\nfn f(n: Int) { n == 0 ? { A } ?? { n == 1 ? { B } ?? { n } } }\nfn g() { match f(3) { Ok(n) => n\n Err(A) => 0 } }",
        &["error[non-exhaustive]@4"],
    );
    rejects("fn g(n: Int) { match n { _ => 0\n 1 => 1 } }", &["error[unreachable]@2"]);
    rejects("fn g(b: Bool) { match b { true => 0 } }", &["error[non-exhaustive]@1"]);
    rejects("fn g(n: Int) { match n { \"a\" => 0\n _ => 1 } }", &["error[pattern]@1"]);
    rejects("fn g(p) { match p { (a, a) => a } }", &["error[pattern]@1"]);
    // The errors of a generic scrutinee are not known: a catch-all after named ones is
    // reachable, and naming only some is not a missing case.
    verified(&format!(
        "{AB}fn g(r) {{ match r {{\n Ok(n) => n\n Err(A) => 0\n Err(e) => 1 }} }}\nfn h(r) {{ match r {{\n Ok(n) => n\n Err(A) => 0\n Err(B) => 1 }} }}"
    ));
    // Machine clause binders are reported as `machine`; an unknown state once.
    rejects(&machine("    A | s, Tick => A\n    s, Read => (s, 0)"), &["error[machine]@9"]);
    rejects(&machine("    Gone, Tick => A\n    s, Read => (s, 0)"), &["error[pattern]@9"]);
}

const AB: &str = "error A\nerror B\n";

const ASK: &str = "effect Ask =\n    | Get -> Int\n    | Put(n: Int) -> Unit\n";
const TICK: &str = "effect T =\n    | Tick -> Unit\n    | Read -> Int\n";

fn machine(clauses: &str) -> String {
    format!(
        "{TICK}machine m() for T {{\n    state =\n        | A\n        | B\n    initial A\n{clauses}\n}}"
    )
}

#[test]
fn effects_implementations_and_machines() {
    rejects(&format!("{ASK}fn f() {{ Ask.Put(\"x\") }}"), &["error[type-mismatch]@4"]);
    rejects(&format!("{ASK}fn f() {{ Ask.Nope }}"), &["error[unknown-operation]@4"]);
    rejects("impl x() for Nope { Get => 1 }", &["error[unknown-effect]@1"]);
    rejects(&format!("{ASK}impl x() for Ask {{ Get => 1 }}"), &["error[handler]@4"]);
    rejects(
        &format!("{ASK}impl x(n: String) for Ask {{\n Get => n\n Put(_) => () }}"),
        &["error[type-mismatch]@5"],
    );
    rejects("fn f() { 1 given 2 }", &["error[handler]@1"]);
    rejects(
        &format!(
            "{ASK}impl k(n: Int) for Ask {{\n Get => n\n Put(_) => () }}\nfn f() {{ Ask.Get given k }}"
        ),
        &["error[handler]@7"],
    );
    rejects(
        "error Nope\neffect E =\n    | Get -> Int\nimpl x() for E { Get => Nope }",
        &["error[no-error-layer]@4"],
    );
    rejects(
        &machine("    A, Tick => 3\n    B, Tick => A\n    s, Read => (s, 0)"),
        &["error[machine]@9"],
    );
    rejects(&machine("    A, Tick => B\n    s, Read => (s, 0)"), &["error[non-exhaustive]@4"]);
    rejects(&machine("    _, Tick => A\n    s, Read => s"), &["error[machine]@10"]);
    rejects(&machine("    _, Tick => A\n    s, Read => (s, \"x\")"), &["error[type-mismatch]@10"]);
}

// --- warnings and incomplete checks -------------------------------------------------------------

#[test]
fn rejects_discarded_results_and_warns_about_literal_only_clause_coverage() {
    // The prototype warns; §8.2 rejects an implicitly discarded result.
    rejects(
        "error A\nfn f() -> Result<Int, A> { Ok(1) }\nfn g() { f()\n 2 }",
        &["error[unused-result]@3"],
    );
    verified("error A\nfn f() -> Result<Int, A> { Ok(1) }\nfn g() { let _ = f()\n 2 }");
    assert_eq!(
        found(
            "effect Ask =\n    | Get(n: Int) -> Int\nimpl x() for Ask {\n Get(1) => 1\n Get(2) => 2\n}"
        ),
        ["warning[non-exhaustive]@3"]
    );
}

/// §5 "Inference and interfaces" 3: a constraint nothing in the declaration group
/// decides is genuinely ambiguous and reported at its source.
#[test]
fn rejects_an_operation_on_a_receiver_of_undetermined_effect() {
    rejects(
        "effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) { x.Get }",
        &["error[ambiguous]@5"],
    );
    // One candidate decides it; an annotation or a later use in a later group does too.
    let r = verified("effect A =\n    | Get -> Int\nfn f(x) { x.Get }");
    assert_eq!(r.types["f"], "fn(A) -> Int");
    verified("effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x: A) { x.Get }");
    rejects("effect A =\n    | Get -> Int\nfn f(x) { x.Nope }", &["error[unknown-operation]@3"]);
}

/// §6.1.8, §6.2, §6.5 "Initialization": a failure in setup or `initial` skips the
/// handled expression and goes to the function that installs the implementation.
#[test]
fn setup_failures_propagate_from_the_installation() {
    let setup = "error A\neffect Ask =\n    | Get -> Int\nimpl x() for Ask {\n    let a = A\n    Get => 1\n}\n";
    verified(setup);
    let r = verified(&format!("{setup}fn main() {{ Ask.Get given x() }}"));
    assert_eq!(r.types["main"], "fn() -> Result<Int, A>");
    rejects(
        &format!("{setup}fn main() -> Int {{ Ask.Get given x() }}"),
        &["error[no-error-layer]@8"],
    );
    let r = verified(
        "error A\neffect Ask =\n    | Get -> Int\nmachine m() for Ask {\n    state = Int\n    initial A\n    _, Get => (0, 1)\n}\nfn main() { Ask.Get given m() }",
    );
    assert_eq!(r.types["main"], "fn() -> Result<Int, A>");
    // An installation the group would have to revisit when the setup's failures grow.
    verified(
        "error E\neffect Ask =\n    | Get -> Int\nimpl x() for Ask {\n    let a = f()\n    let b = E\n    Get => 1\n}\nfn f() { Ask.Get given x() }",
    );
}

/// §8.3.3: completion is decided at the generic definition with rigid parameters, so
/// a payload of a generic type is wrapped like any other.
#[test]
fn completes_a_generic_payload_at_its_definition() {
    let r =
        verified("fn raise(r) {\n    match r {\n        Ok(n) => n\n        Err(e) => e\n    }\n}");
    assert_eq!(r.types["raise"], "fn(Result<'a, Never>) -> Result<'a, Never>");
}

#[test]
fn reports_what_it_cannot_establish_instead_of_verifying_it() {
    // A receiver whose effect only a later use in its group determines.
    let (_, r) = report(RECEIVER_LATER);
    assert_eq!(r.status, Status::Incomplete);
    let codes: Vec<String> = r.diagnostics.iter().map(|d| d.code.to_string()).collect();
    assert_eq!(codes, ["unchecked"]);
    // An installation checked before its setup's failures were all known.
    assert_eq!(
        found(
            "error E\neffect Ask =\n    | Get -> Int\nfn f() { Ask.Get given x() }\nimpl x() for Ask {\n    let a = f()\n    let b = E\n    Get => 1\n}"
        ),
        ["incomplete[unchecked]@4"]
    );
}

const RECEIVER_LATER: &str = "effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) {\n    let n = x.Get\n    g(x)\n}\nfn g(y: A) -> Int { f(y) }";

#[test]
fn load_gates_on_the_report() {
    let unchecked = source(RECEIVER_LATER);
    let e = load(&unchecked, LoadPolicy::RequireVerified).expect_err("incomplete");
    assert_eq!(e.status, Status::Incomplete);
    assert!(load(&unchecked, LoadPolicy::AllowIncomplete).is_ok());
    let bad = source("fn f() -> Int { 1 + \"one\" }");
    assert_eq!(
        load(&bad, LoadPolicy::AllowIncomplete).expect_err("rejected").status,
        Status::Rejected
    );
}

#[test]
fn wildcard_and_named_continuations_constrain_the_handled_answer() {
    verified(
        r#"
effect Ask = | Get -> Int
impl stop() for Ask { Get, _ => 7 }
impl adjust() for Ask { Get, k => k(10) + 1 }
fn main() -> (Int, Int) {
    (Ask.Get * 2 given stop(), Ask.Get * 2 given adjust())
}
"#,
    );
    rejects(
        r#"
effect Ask = | Read(Int) -> Int
impl bad() for Ask { Read(k), k => 1 }
"#,
        &["error[pattern]@3"],
    );
}

#[test]
fn indexed_lists_are_typed() {
    verified(
        "fn grid() -> Int {
    mut g = List.filled(8, List.filled(8, 0))
    g[0][0] = 1
    g[0][0]
}
fn get(xs: List<String>) -> String? {
    List.get(xs, 0)
}",
    );
    rejects("fn f() -> Int {\n    let xs = [1]\n    xs[\"a\"]\n}", &["error[type-mismatch]@3"]);
    rejects(
        "fn f() -> Int {\n    let xs = [1]\n    xs[0] = 2\n    0\n}",
        &["error[immutable-assign]@3"],
    );
    rejects(
        "fn f() -> Int {\n    mut xs = [1]\n    xs[0] = \"a\"\n    0\n}",
        &["error[type-mismatch]@3"],
    );
    rejects("fn f() -> Int {\n    let n = 3\n    n[0]\n}", &["error[type-mismatch]@3"]);
}
