//! Requirement-row inference (§5): the rows in [`CheckReport::signatures`] and the
//! bounds of written `requires` clauses.

use telos_check::{CheckReport, DeclKind, Status, check};
use telos_core::Source;

fn report(text: &str) -> (Source, CheckReport) {
    let s = Source::new("test.telos", text).expect("small");
    let program = telos_syntax::parse(&s).expect("parses");
    let r = check(&program);
    (s, r)
}

#[track_caller]
fn verified(text: &str) -> CheckReport {
    let (s, r) = report(text);
    let rendered: Vec<String> = r.diagnostics.iter().map(|d| d.render(&s)).collect();
    assert_eq!(r.status, Status::Verified, "{}", rendered.join("\n"));
    r
}

#[track_caller]
fn rows(r: &CheckReport, expected: &[(&str, &[&str])]) {
    for (name, row) in expected {
        let got = r.requirements(name).unwrap_or_else(|| panic!("no signature for {name}"));
        assert_eq!(got, *row, "requirements of {name}");
    }
}

/// The messages of the error diagnostics.
fn errors(text: &str) -> Vec<String> {
    let (_, r) = report(text);
    r.errors().map(|d| format!("{}: {}", d.code, d.message)).collect()
}

const EFFECTS: &str = "
effect Counter =
    | Next -> Int
effect Log =
    | Say(String)
impl counting(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}
impl quiet() for Log {
    Say(_) => ()
}
";

fn with_effects(body: &str) -> String {
    format!("{EFFECTS}{body}")
}

#[test]
fn performing_and_calling_add_requirements() {
    let r = verified(&with_effects(
        "
fn next() { Counter.Next }
fn say(s: String) { Log.Say(s) }
fn both() { say(\"x\")
    next() }
fn pure(n: Int) { n + 1 }
",
    ));
    rows(
        &r,
        &[("next", &["Counter"]), ("say", &["Log"]), ("both", &["Counter", "Log"]), ("pure", &[])],
    );
}

#[test]
fn with_discharges_the_handled_effect_and_adds_the_handlers_needs() {
    let r = verified(&with_effects(
        "
impl chatty() for Counter {
    Next => {
        Log.Say(\"next\")
        1
    }
}
fn counted() { (Counter.Next + Counter.Next) given counting(0) }
fn logged() { Counter.Next given chatty() }
fn nested() { (Counter.Next given chatty()) given quiet() }
",
    ));
    rows(&r, &[("counted", &[]), ("chatty", &["Log"]), ("logged", &["Log"]), ("nested", &[])]);
}

#[test]
fn callbacks_make_a_row_polymorphic() {
    let r = verified(&with_effects(
        "
fn apply(f) { f() }
fn twice(f) { f()
    f() }
fn uses() { apply(fn() { Counter.Next }) }
fn pure() { apply(fn() { 1 }) }
fn logs() { twice(fn() { Log.Say(\"x\") }) }
",
    ));
    rows(&r, &[("apply", &[]), ("uses", &["Counter"]), ("pure", &[]), ("logs", &["Log"])]);
    let apply = &r.signatures["apply"];
    assert_eq!(apply.kind, DeclKind::Function);
    assert_eq!(apply.callback_params, [0]);
    assert!(r.signatures["uses"].callback_params.is_empty());
}

#[test]
fn a_returned_closure_carries_its_row_to_its_callers() {
    let r = verified(&with_effects(
        "
fn make() { fn() { Counter.Next } }
fn run() { let f = make()
    f() }
fn keep() { make() }
",
    ));
    rows(&r, &[("make", &[]), ("run", &["Counter"]), ("keep", &[])]);
}

#[test]
fn recursion_reaches_a_fixed_point() {
    let r = verified(&with_effects(
        "
fn even(n: Int) -> Bool { if n == 0 { true } else { odd(n - 1) } }
fn odd(n: Int) -> Bool { if n == 0 { false } else { Log.Say(\"odd\")
    even(n - 1) } }
fn loop_(n: Int) -> Int { if n == 0 { Counter.Next } else { loop_(n - 1) } }
",
    ));
    rows(&r, &[("even", &["Log"]), ("odd", &["Log"]), ("loop_", &["Counter"])]);
}

#[test]
fn private_cells_are_discharged_and_escaping_ones_require_heap() {
    let r = verified(
        "
fn local() { mut n = 0
    n = n + 1
    n }
fn callback_finishes_locally() { mut n = 0
    let bump = fn() { n = n + 1 }
    bump()
    bump()
    n }
fn counter() { mut count = 0
    fn() { count = count + 1
        count } }
fn uses_counter() { let c = counter()
    c() }
fn snapshot() { mut count = 0
    count = 5
    let s = count
    fn() { s } }
",
    );
    rows(
        &r,
        &[
            ("local", &[]),
            ("callback_finishes_locally", &[]),
            ("counter", &["Heap"]),
            ("uses_counter", &["Heap"]),
            ("snapshot", &[]),
        ],
    );
}

#[test]
fn a_closure_stored_in_an_outer_cell_escapes() {
    let r = verified(
        "
fn stash() { mut keep = fn() { 0 }
    let inner = fn() { mut n = 0
        keep = fn() { n }
        n }
    inner()
    keep() }
",
    );
    rows(&r, &[("stash", &["Heap"])]);
}

#[test]
fn handler_setup_and_clauses_are_due_at_installation() {
    let r = verified(&with_effects(
        "
impl noisy() for Counter {
    Log.Say(\"installed\")
    Next => 1
}
fn installs() { Counter.Next given noisy() }
",
    ));
    rows(&r, &[("noisy", &["Log"]), ("installs", &["Log"])]);
    let noisy = &r.signatures["noisy"];
    assert_eq!(noisy.kind, DeclKind::Implementation);
    assert_eq!(noisy.effect.as_deref(), Some("Counter"));
}

#[test]
fn a_declared_row_bounds_the_inferred_one() {
    let errs = errors(&with_effects("fn bad() -> Int requires {} { Counter.Next }"));
    assert_eq!(errs, ["requirements: bad requires Counter outside its declared requirements"]);
    let errs = errors(&with_effects(
        "fn bad() -> Int requires Counter { Log.Say(\"x\")
    Counter.Next }",
    ));
    assert_eq!(errs, ["requirements: bad requires Log outside its declared requirements"]);
    let errs = errors(&with_effects("fn f() { let g = fn() requires {} { Counter.Next }\n g() }"));
    assert_eq!(errs, ["requirements: closure requires Counter outside its declared requirements"]);
    let errs = errors("fn leak() requires {} { mut n = 0\n fn() { n } }");
    assert_eq!(errs, ["requirements: leak requires Heap outside its declared requirements"]);
}

#[test]
fn a_declared_row_is_what_callers_see() {
    let r = verified(&with_effects(
        "
fn wide() -> Int requires { Counter, Log } { Counter.Next }
fn caller() { wide() }
fn heap() requires Heap { mut n = 0
    fn() { n } }
",
    ));
    rows(
        &r,
        &[("wide", &["Counter", "Log"]), ("caller", &["Counter", "Log"]), ("heap", &["Heap"])],
    );
    assert_eq!(
        r.signatures["wide"].declared.as_deref(),
        Some(&["Counter".to_owned(), "Log".to_owned()][..])
    );
    assert_eq!(r.signatures["caller"].declared, None);
}

#[test]
fn machines_check_their_bound() {
    let errs = errors(&with_effects(
        "
effect Door =
    | Open
machine door() for Door requires {} {
    state =
        | Closed
        | Opened

    initial Closed

    Closed, Open => {
        Log.Say(\"open\")
        Opened
    }
    Opened, Open => Opened
}
",
    ));
    assert_eq!(errs, ["requirements: machine door requires Log outside its declared requirements"]);
}

#[test]
fn live_references_are_not_implicit_requirements() {
    let r = verified(&with_effects(
        "
fn via(c: Counter) { c.Next }
fn installs() { via(Counter) }
",
    ));
    rows(&r, &[("via", &[])]);
}

#[test]
fn partial_application_runs_nothing_until_called() {
    let r = verified(&with_effects(
        "
fn add(a: Int, b: Int) { Log.Say(\"add\")
    a + b }
fn partial() { add(1, _) }
fn full() { let f = add(1, _)
    f(2) }
",
    ));
    rows(&r, &[("partial", &[]), ("full", &["Log"])]);
}

/// The cases of `test/interpreter.test.js` that read `signature(...).requirements`.
#[test]
fn agrees_with_the_prototype_signatures() {
    let r = verified(&with_effects(
        "
fn draw() -> Int requires Counter { Counter.Next }
fn later() requires {} { fn() { draw() } }
fn main() {
    let work = later() given counting(1)
    (work() given counting(10), work() given counting(20), draw() given counting(1))
}
fn a(n) { if n == 0 { Counter.Next } else { b(n - 1) } }
fn b(n) { a(n) }
fn c() requires { Log, Counter } { b(3) }
fn main2() requires {} { b(3) given counting(4) }
",
    ));
    rows(
        &r,
        &[
            ("later", &[]),
            ("main", &[]),
            ("b", &["Counter"]),
            ("c", &["Counter", "Log"]),
            ("main2", &[]),
        ],
    );
}

#[test]
fn list_callbacks_are_local_but_closures_they_return_escape() {
    // §5.2: List.map and List.each run their callback during the call, so a callback
    // over a `mut` is discharged; a closure the callback returns leaves through the
    // result and keeps the cell alive.
    let r = verified(
        "
fn local_sum() -> Int requires {} { mut count = 0
    let xs = List.map([1, 2], fn(x) { count + x })
    List.each(xs, fn(x) { count = count + x })
    count }
fn makers() -> List<fn() -> Int> { mut count = 0
    List.map([1, 2], fn(x) { fn() { count + x } }) }
",
    );
    rows(&r, &[("local_sum", &[]), ("makers", &["Heap"])]);
    let errs = errors(
        "fn makers() -> List<fn() -> Int> requires {} { mut count = 0
    List.map([1, 2], fn(x) { fn() { count + x } }) }",
    );
    assert_eq!(errs, ["requirements: makers requires Heap outside its declared requirements"]);
}

#[test]
fn a_captured_cell_is_reported_where_the_closure_captures_it() {
    // §5.2: the diagnostic names the cell and points at its use in the closure, not
    // at the declaration whose callable type excludes Heap.
    let text = "fn reader() -> (fn() -> Int requires {}) requires Heap {
    mut count = 0
    let g = fn() { count }
    g
}";
    let (s, r) = report(text);
    let rendered: Vec<String> = r.errors().map(|d| d.render(&s)).collect();
    assert_eq!(
        rendered,
        [
            "test.telos:3:20: error[requirements]: This closure captures `count`, a `mut` declared outside it, so calling it requires Heap (§5.2), outside the declared requirements of the callable type"
        ]
    );
}

#[test]
fn described_effects_require_evidence_only_when_performed() {
    let r = verified(
        r#"
effect Database =
    | Get(key: String) -> String?

fn direct(key: String) -> String? { Database.Get(key) }
fn request(key: String) -> Effect<Database, String?> requires {} {
    describe Database.Get(key)
}
fn perform(req: Effect<Database, String?>) -> String? {
    Effect.perform(req)
}
fn inferred() { describe Database.Get("test") }
"#,
    );
    rows(
        &r,
        &[
            ("direct", &["Database"]),
            ("request", &[]),
            ("perform", &["Database"]),
            ("inferred", &[]),
        ],
    );
    assert_eq!(r.types["inferred"], "fn() -> Effect<Database, String?>");
}

#[test]
fn rejects_retired_effect_request_spellings() {
    for program in [
        "effect E = | Get -> Int\nfn old_type(r: Op<E, Int>) { r }",
        "effect E = | Get -> Int\nfn old_namespace() { Op.invoke(describe E.Get) }",
        "effect E = | Get -> Int\nfn old_method() { Effect.invoke(describe E.Get) }",
        "effect E = | Get -> Int\nfn wrong_order(r: Effect<Int, E>) { r }",
        "fn invalid_interface(r: Effect<Int>) { r }",
        "effect E = | Get -> Int\nfn wrong_arity(r: Effect<E, Int, Int>) { r }",
    ] {
        let (_, r) = report(program);
        assert_eq!(r.status, Status::Rejected, "{program}");
    }
}
