//! Generic effects, callable type annotations, requirement row variables and full
//! computation rows (spec §5.6, §5.8), through a checked load and a real run.

use telos::load;
use telos_core::Source;

#[track_caller]
fn run(text: &str) -> String {
    let source = Source::new("generics.telos", text).expect("source");
    let program = load(&source).unwrap_or_else(|e| panic!("loads: {e:?}"));
    program.call("main", &[]).expect("runs").to_string()
}

#[track_caller]
fn rejected(text: &str, message: &str) {
    let source = Source::new("generics.telos", text).expect("source");
    let Err(error) = load(&source) else { panic!("loads: {text}") };
    let shown = format!("{error:?}");
    assert!(shown.contains(message), "{message} not in {shown}");
}

const GENERIC_EFFECT: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl hexadecimal() for Display<Int> {
    Show(value) => "hex"
}

impl quoted() for Display<String> {
    Show(value) => "'{value}'"
}

fn render<T>(value: T) -> String requires Display<T> {
    Display.Show(value)
}

fn main() {
    (render(42) given hexadecimal, render("a") given quoted)
}
"#;

const GENERIC_IMPL: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl optional<T>() for Display<T?> {
    Show(value) => match value {
        Some(v) => "some"
        None => "none"
    }
}

fn none_int() -> Int? {
    None
}

fn main() {
    (Display.Show(Some(1)), Display.Show(none_int())) given optional
}
"#;

const FULL_ROWS: &str = r#"
error Zero

fn check(n: Int) -> Result<Int, Zero> {
    if n == 0 { Zero } else { n }
}

fn half(n: Int) -> Int? {
    if n == 1 { None } else { Some(n / 2) }
}

fn call_through<A, R>(work: fn() -> A ..R) -> A ..R {
    work()*
}

fn twice_through<A, R>(work: fn() -> A ..R) -> A ..R {
    let first = call_through(work)*
    call_through(work)*
}

fn traverse<A, B, R>(items: List<A>, f: fn(A) -> B ..R) -> List<B> ..R {
    mut results = []
    for item in items {
        let value = f(item)*
        results = [value]
    }
    results
}

fn main() {
    (
        twice_through(fn() { check(3) }),
        twice_through(fn() { half(1) }),
        traverse([1, 2, 3], fn(n) { check(n) }),
        traverse([1, 0, 3], fn(n) { check(n) }),
        traverse([4, 2], half),
        traverse([4, 1], half),
        traverse([4, 1], fn(n) { n + 1 })
    )
}
"#;

const ROW_VARIABLES: &str = r#"
effect Logger =
    | Info(message: String) -> Unit

effect Counter =
    | Next -> Int

impl quiet() for Logger {
    Info(message) => ()
}

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

error Zero

fn check(n: Int) -> Result<Int, Zero> {
    if n == 0 { Zero } else { n }
}

fn logged<A, R>(work: fn() -> A ..R, message: String) -> A ..R requires Logger {
    Logger.Info(message)
    work()*
}

fn with_log<R>(f: fn() -> Int requires { Logger, ..R }) -> Int requires R {
    f() given quiet
}

fn main() {
    let a = logged(fn() { check(0) }, "x") given quiet
    let b = with_log(fn() { Logger.Info("hi")
        Counter.Next }) given counting_from(4)
    (a, b)
}
"#;

#[test]
fn a_generic_effect_is_instantiated_per_declaration() {
    assert_eq!(run(GENERIC_EFFECT), r#"("hex", "'a'")"#);
    assert_eq!(run(GENERIC_IMPL), r#"("some", "none")"#);
}

#[test]
fn effect_arguments_constrain_requests_and_clauses() {
    rejected(
        "effect Display<T> =\n    | Show(value: T) -> String\n\
         fn bad(value: String) -> String requires Display<Int> { Display.Show(value) }",
        "Argument 1 of operation Show: expected Int, found String",
    );
    rejected(
        "effect Display<T> =\n    | Show(value: T) -> String\n\
         impl wrong() for Display<Int> { Show(value) => value }",
        "expected String, found Int",
    );
    rejected(
        "effect Display<T> =\n    | Show(value: T) -> String\n\
         fn bad(value: Int) -> String requires Display { Display.Show(value) }",
        "Display takes 1 type argument(s), got 0",
    );
}

#[test]
fn star_consumes_exactly_the_callers_projection() {
    assert_eq!(run(FULL_ROWS), "(Ok(3), None, Ok([3]), Err(Zero), Some([1]), None, [2])");
    assert_eq!(run(ROW_VARIABLES), "(Err(Zero), 4)");
}

#[test]
fn star_needs_a_symbolic_full_row() {
    rejected(
        "error Zero\nfn check(n: Int) -> Result<Int, Zero> { if n == 0 { Zero } else { n } }\n\
         fn concrete() -> Int { check(1)* }",
        "use !, ? or !?",
    );
    rejected(
        "fn wrong<A, R, S>(work: fn() -> A ..R) -> A ..S { work()* }",
        "* forwards the row R, but the enclosing function's return spreads S",
    );
    rejected(
        "fn through<A, R>(work: fn() -> A ..R) -> A ..R { work()* }\n\
         fn main() { let f = through\n 1 }",
        "cannot be used as a value",
    );
}

const CANONICAL: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl Display<Int> {
    Show(value) => "int"
}

impl<T> Display<T?> requires Display<T> {
    Show(value) => match value {
        Some(v) => Display.Show(v)
        None => "none"
    }
}

impl hexadecimal() for Display<Int> {
    Show(value) => "hex"
}
"#;

#[test]
fn an_inferred_generic_requirement_is_resolved_at_each_call() {
    // `show` declares nothing: its `Display<T>` is exported and each call resolves it.
    let text = format!(
        "{CANONICAL}
fn show<T>(value: T) -> String {{
    Display.Show(value)
}}

fn main() {{
    (show(1), show(1) given hexadecimal, show(Some(1)), show(Some(1)) given hexadecimal)
}}
"
    );
    assert_eq!(run(&text), r#"("int", "hex", "int", "hex")"#);
}

#[test]
fn a_canonical_choice_in_a_callee_stays_fixed() {
    let text = format!(
        "{CANONICAL}
fn fixed() -> String {{
    Display.Show(7)
}}

fn main() {{
    fixed() given hexadecimal
}}
"
    );
    assert_eq!(run(&text), r#""int""#);
}

#[test]
fn overlapping_and_ambiguous_canonical_heads_are_rejected() {
    rejected(
        r#"
effect Display<T> =
    | Show(value: T) -> String

impl<T> Display<T> {
    Show(value) => "any"
}

impl Display<Int> {
    Show(value) => "int"
}
"#,
        "overlaps an earlier one",
    );
}

#[test]
fn a_cyclic_prerequisite_chain_is_rejected() {
    rejected(
        r#"
effect Display<T> =
    | Show(value: T) -> String

impl<T> Display<T?> requires Display<T??> {
    Show(value) => "loop"
}

fn main() {
    Display.Show(Some(1))
}
"#,
        "does not terminate",
    );
}

// --- routing by instance (§5.6.1) ---------------------------------------------
//
// The runtime finds evidence by effect name; the checker routes each request to the
// instance it chose, rebinding it past nearer installations of other instances, and
// rejects what it cannot route rather than let a request reach the wrong instance.

const INSTANCES: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl intd() for Display<Int> {
    Show(value) => "int"
}

impl optd() for Display<Int?> {
    Show(value) => "opt"
}

impl strd() for Display<String> {
    Show(value) => "str"
}
"#;

#[test]
fn a_request_skips_a_nearer_installation_of_another_instance() {
    let text = format!(
        "{INSTANCES}
fn shown() -> String requires Display<Int> {{ Display.Show(1) }}

fn inferred() {{ Display.Show(1) }}

fn main() {{
    (
        ({{ Display.Show(1) }} given optd) given intd,
        ({{ Display.Show(Some(1)) }} given optd) given intd,
        ({{ shown() }} given optd) given intd,
        ({{ inferred() }} given optd) given intd
    )
}}
"
    );
    assert_eq!(run(&text), r#"("int", "opt", "int", "int")"#);
}

#[test]
fn a_declared_requirement_is_rebound_past_an_installation_in_the_body() {
    let text = format!(
        "{INSTANCES}
fn f() -> String requires Display<Int> {{
    {{ Display.Show(1) }} given optd
}}

fn main() {{
    f() given intd
}}
"
    );
    assert_eq!(run(&text), r#""int""#);
}

#[test]
fn a_canonical_clause_reaches_its_prerequisite_past_its_own_installation() {
    let text = r#"
effect Display<T> =
    | Show(value: T) -> String

impl<T> Display<T?> requires Display<T> {
    Show(value) => match value {
        Some(v) => { Display.Show(v) } given optd
        None => "none"
    }
}

impl intd() for Display<Int> {
    Show(value) => "int"
}

impl optd() for Display<Int?> {
    Show(value) => "optd"
}

fn main() {
    (Display.Show(Some(1)) given intd, Display.Show(None) given intd)
}
"#;
    assert_eq!(run(text), r#"("int", "none")"#);
}

#[test]
fn operands_are_evaluated_outside_the_selected_installations() {
    // The inner request is answered by `intd`; only the outer one by the canonical
    // `Display<String>`, which would otherwise capture it.
    let text = r#"
effect Display<T> =
    | Show(value: T) -> String

impl Display<String> {
    Show(value) => "canon:{value}"
}

impl intd() for Display<Int> {
    Show(value) => "intd"
}

fn main() {
    Display.Show(Display.Show(1)) given intd
}
"#;
    assert_eq!(run(text), r#""canon:intd""#);
}

#[test]
fn a_requirement_another_instance_cannot_answer_is_passed_on() {
    let text = format!(
        "{INSTANCES}
fn f<T>(x: T) -> String requires Display<T> {{
    Display.Show(x)
}}

effect Log =
    | Say(value: Int) -> Unit

fn g() -> String requires Log {{
    f(1) given strd
}}

fn main() {{ \"x\" }}
"
    );
    rejected(&text, "g requires Display outside its declared requirements");
    // Inferred, the requirement joins main's row instead of being answered by `strd`.
    let text = format!(
        "{INSTANCES}
fn f<T>(x: T) -> String requires Display<T> {{
    Display.Show(x)
}}

fn main() {{
    f(1) given strd
}}
"
    );
    let source = Source::new("generics.telos", &text).expect("source");
    let program = load(&source).unwrap_or_else(|e| panic!("loads: {e:?}"));
    let error = program.call("main", &[]).expect_err("Display<Int> is not provided");
    assert!(format!("{error:?}").contains("main requires host capabilities"), "{error:?}");
}

#[test]
fn closures_and_function_values_carry_generic_evidence() {
    // A closure's request is answered where it is called: `with optd` there does not
    // answer Display<Int>, so f's incoming instance does.
    let closure = format!(
        "{INSTANCES}
fn f() -> String requires Display<Int> {{
    let g = fn() {{ Display.Show(1) }}
    g() given optd
}}

fn main() {{ f() given intd }}
"
    );
    assert_eq!(run(&closure), r#""int""#);
    // Several closures over several instances, each call resolved where it happens.
    let calls = format!(
        "{INSTANCES}
impl intd2() for Display<Int> {{
    Show(value) => \"int2\"
}}

fn main() {{
    let f = fn(x: Int) {{ Display.Show(x) }}
    let h = fn(s: String) {{ Display.Show(s) }}
    let o = fn() {{ Display.Show(Some(1)) }}
    let g = fn(y: Int) {{ f(y) }}
    (({{ (f(1), h(\"s\"), o(), {{ f(1) }} given intd2, {{ g(1) }} given intd2) }} given intd) given strd) given optd
}}
"
    );
    assert_eq!(run(&calls), r#"("int", "str", "opt", "int2", "int2")"#);
    let value = format!(
        "{INSTANCES}
fn shown() -> String requires Display<Int> {{ Display.Show(1) }}

fn main() {{
    let g = shown
    g() given intd
}}
"
    );
    assert_eq!(run(&value), r#""int""#);
    let operation = format!(
        "{INSTANCES}
fn main() {{
    let show = Display.Show
    let again = Display.Show
    ((show(1), again(\"s\")) given intd) given strd
}}
"
    );
    assert_eq!(run(&operation), r#"("int", "str")"#);
    let partial = format!(
        "{INSTANCES}
fn two(a: Int, b: Int) -> String requires Display<Int> {{ Display.Show(a) }}

fn main() {{
    let p = two(_, 1)
    p(2) given intd
}}
"
    );
    assert_eq!(run(&partial), r#""int""#);
}

#[test]
fn callable_parameters_carry_their_declared_instances() {
    let text = format!(
        "{INSTANCES}
impl intd2() for Display<Int> {{
    Show(value) => \"int2\"
}}

fn show<T>(x: T) -> String requires Display<T> {{ Display.Show(x) }}

fn apply(f: fn(Int) -> String requires Display<Int>, x: Int) -> (String, String) requires Display<Int> {{
    (f(x), {{ f(x) }} given intd2)
}}

fn applys(f: fn(String) -> String requires Display<String>, x: String) -> String requires Display<String> {{
    f(x)
}}

fn forward(g: fn(Int) -> String requires Display<Int>) -> (String, String) requires Display<Int> {{
    apply(g, 2)
}}

fn main() {{
    let c = fn(x: Int) {{ Display.Show(x) }}
    ((apply(c, 1), apply(show, 1), applys(show, \"s\"), forward(fn(x: Int) {{ Display.Show(x) }})) given intd) given strd
}}
"
    );
    assert_eq!(run(&text), r#"(("int", "int2"), ("int", "int2"), "str", ("int", "int2"))"#);
    // A function value needing another instance than the parameter declares.
    let mismatch = format!(
        "{INSTANCES}
fn apply(f: fn(Int) -> String requires Display<Int>, x: Int) -> String requires Display<Int> {{ f(x) }}

fn main() {{
    (apply(fn(x: Int) {{ Display.Show(\"s\") }}, 1) given intd) given strd
}}
"
    );
    rejected(&mismatch, "but its destination declares Display<Int>");
}

#[test]
fn stored_generic_requests_are_resolved_on_invocation() {
    let returned = format!(
        "{INSTANCES}
fn mk() -> fn(Int) -> String requires Display<Int> {{
    fn(x: Int) {{ Display.Show(x) }}
}}

fn main() {{ mk()(1) given intd }}
"
    );
    assert_eq!(run(&returned), r#""int""#);
    let cell = format!(
        "{INSTANCES}
fn main() {{
    mut f = fn(x: Int) {{ Display.Show(x) }}
    f(1) given intd
}}
"
    );
    assert_eq!(run(&cell), r#""int""#);
    let projected = format!(
        "{INSTANCES}
type Box = {{ f: fn(Int) -> String }}

fn main() {{
    let b: Box = {{ f: fn(x: Int) {{ Display.Show(x) }} }}
    b.f(1) given intd
}}
"
    );
    assert_eq!(run(&projected), r#""int""#);
    let parameter = format!(
        "{INSTANCES}
fn keep(f: fn(Int) -> String requires Display<Int>) -> fn(Int) -> String requires Display<Int> {{ f }}

fn main() {{ keep(fn(x: Int) {{ Display.Show(x) }})(1) given intd }}
"
    );
    assert_eq!(run(&parameter), r#""int""#);
    let stored = format!(
        "{INSTANCES}
fn two(a: Int, b: Int) -> String requires Display<Int> {{ Display.Show(a) }}

fn main() {{
    let p = [two(_, 1)]
    p[0](2) given intd
}}
"
    );
    assert_eq!(run(&stored), r#""int""#);
    let operation = format!(
        "{INSTANCES}
fn main() {{
    let p = [Display<Int>.Show]
    p[0](2) given intd
}}
"
    );
    assert_eq!(run(&operation), r#""int""#);
}

const READERS: &str = r#"
effect Read<T> = Get -> T
impl number(n: Int) for Read<Int> { Get => n }
impl text() for Read<String> { Get => "hello" }
"#;

#[test]
fn a_stored_closure_uses_the_callers_key_and_keeps_its_ordinary_captures() {
    let program = r#"
type Action = | Local(fn() -> Int requires Read<Int>)
fn make(delta: Int) -> Action requires {} {
    Local(fn() -> Int requires Read<Int> { Read.Get + delta })
}
fn main() requires {} {
    let action = make(10)
    match action {
        Local(f) => ((f() given text()) given number(1), f() given number(2))
    }
}
"#;
    assert_eq!(run(&format!("{READERS}{program}")), "(11, 12)");
}

#[test]
fn stored_layouts_are_instantiated_with_their_result_types() {
    let program = r#"
fn make<T>(sample: T) -> (fn() -> T requires Read<T>) requires {} {
    fn() -> T requires Read<T> { Read.Get }
}
fn main() requires {} {
    let a = make(1)
    let b = make("x")
    (a(), b()) given { number(3), text() }
}
"#;
    assert_eq!(run(&format!("{READERS}{program}")), r#"(3, "hello")"#);
}

#[test]
fn generic_variant_payloads_instantiate_their_own_evidence() {
    let program = r#"
type Action<A> = | Local(fn() -> A requires Read<A>)
fn make<T>(sample: T) -> Action<T> requires {} {
    Local(fn() -> T requires Read<T> { Read.Get })
}
fn invoke<T>(action: Action<T>) -> T requires Read<T> {
    match action { Local(f) => f() }
}
fn main() requires {} {
    (invoke(make("x")), invoke(make(5))) given { number(7), text() }
}
"#;
    assert_eq!(run(&format!("{READERS}{program}")), r#"("hello", 7)"#);
}

#[test]
fn a_returned_callback_adapts_the_order_of_multiple_instances() {
    let program = r#"
fn make() -> (fn() -> (Int, String) requires { Read<String>, Read<Int> }) requires {} {
    fn() -> (Int, String) requires { Read<String>, Read<Int> } {
        (Read<Int>.Get, Read<String>.Get)
    }
}
fn apply(f: fn() -> (Int, String) requires { Read<Int>, Read<String> })
    requires { Read<Int>, Read<String> } { f() }
fn main() requires {} { apply(make()) given { number(5), text() } }
"#;
    assert_eq!(run(&format!("{READERS}{program}")), r#"(5, "hello")"#);
}

#[test]
fn stored_requirements_survive_inference_and_cell_updates() {
    let program = r#"
fn make() { [fn() -> Int { Read<Int>.Get }] }
fn main() requires {} {
    let actions = make()
    mut f = actions[0]
    let a = (f() given text()) given number(7)
    f = fn() -> Int { Read<Int>.Get + 1 }
    (a, (f() given text()) given number(8))
}
"#;
    assert_eq!(run(&format!("{READERS}{program}")), "(7, 9)");
}

#[test]
fn canonical_resolution_of_a_stored_requirement_happens_at_each_call() {
    let program = r#"
impl Read<Int> { Get => 9 }
fn make() -> (fn() -> Int requires Read<Int>) requires {} {
    fn() -> Int requires Read<Int> { Read.Get }
}
fn main() requires {} {
    let f = make()
    (f(), f() given number(8), f())
}
"#;
    assert_eq!(run(&format!("{READERS}{program}")), "(9, 8, 9)");
}

#[test]
fn stored_functions_preserve_key_checks_and_scoped_lifetimes() {
    for (program, diagnostic) in [
        (
            r#"
fn make() { fn() -> Int { Read<Int>.Get } }
fn main() requires {} { make()() given text() }
"#,
            "main requires Read",
        ),
        (
            r#"
fn main() {
    let f: fn() -> Int requires Read<String> = fn() -> Int requires Read<Int> { Read.Get }
    f() given text()
}
"#,
            "needs Read<Int>",
        ),
        (
            r#"
fn make() { { fn() { reader.Get } } given number(1) as reader }
fn main() { make()() }
"#,
            "retains `reader`",
        ),
    ] {
        rejected(&format!("{READERS}{program}"), diagnostic);
    }
}

#[test]
fn multiple_instances_in_closures_and_declarations() {
    let two_types = format!(
        "{INSTANCES}
fn main() {{
    let f = fn(x: Int, s: String) {{ (Display.Show(x), Display.Show(s)) }}
    (f(1, \"s\") given intd) given strd
}}
"
    );
    assert_eq!(run(&two_types), r#"("int", "str")"#);
    let twice = format!(
        "{INSTANCES}
fn f(a: Int, b: String) -> String requires {{ Display<Int>, Display<String> }} {{
    Display.Show(a)
}}

fn main() {{ (f(1, \"s\") given intd) given strd }}
"
    );
    assert_eq!(run(&twice), r#""int""#);
}

#[test]
fn prerequisites_must_shrink_along_a_cycle() {
    rejected(
        r#"
effect Display<T> =
    | Show(value: T) -> String

effect Debug<T> =
    | Dbg(value: T) -> String

impl<T> Display<T?> requires Debug<T?> {
    Show(value) => "opt"
}

impl<T> Debug<T> requires Display<T> {
    Dbg(value) => "dbg"
}
"#,
        "is not structurally smaller than the head",
    );
    // A prerequisite of another effect that cannot lead back is not constrained.
    let text = r#"
effect Display<T> =
    | Show(value: T) -> String

effect Debug<T> =
    | Dbg(value: T) -> String

impl Debug<Int?> {
    Dbg(value) => "dbg"
}

impl<T> Display<T?> requires Debug<T?> {
    Show(value) => Debug.Dbg(value)
}

fn main() {
    Display.Show(Some(1))
}
"#;
    assert_eq!(run(text), r#""dbg""#);
}

const PLUS: &str = "effect Display<T> =
    | Show(value: T) -> String

impl plus() for Display<Int> {
    Show(value) => {
        let n = value + 1
        \"{n}\"
    }
}
";

/// §5.6: a request through a `with ... as` alias checks against the installed
/// instance's type arguments, called directly, partially applied or bound. Before,
/// a live reference's arguments were unconstrained and `d.Show(\"s\")` failed only at
/// run time inside `plus`.
#[test]
fn a_receiver_alias_checks_the_instance_arguments() {
    let ok = format!(
        "{PLUS}
fn main() {{
    {{
        let f = d.Show
        (d.Show(1), d.Show(_)(2), f(3))
    }} given plus as d
}}"
    );
    assert_eq!(run(&ok), "(\"2\", \"3\", \"4\")");
    for call in ["d.Show(\"s\")", "d.Show(_)(\"s\")", "{ let f = d.Show\n f(\"s\") }"] {
        let program = format!("{PLUS}\nfn main() {{\n    {{ {call} }} given plus as d\n}}");
        rejected(&program, "expected Int, found String");
    }
}

/// §5.6, §6.1.1: a live reference of a generic effect that is not a `with ... as`
/// alias does not say which instance it is; this prototype rejects requests through
/// it rather than check them against unconstrained arguments.
#[test]
fn rejects_requests_through_an_untracked_generic_reference() {
    let passed = format!(
        "{PLUS}
fn show_through(r) {{ r.Show(\"s\") }}
fn main() {{
    {{ show_through(d) }} given plus as d
}}"
    );
    rejected(&passed, "does not say which instance it is");
    let rebound = format!(
        "{PLUS}
fn main() {{
    {{
        let e = d
        e.Show(1)
    }} given plus as d
}}"
    );
    rejected(&rebound, "does not say which instance it is");
}

#[test]
fn keyed_calls_forward_in_callee_order_and_share_equal_keys() {
    let text = format!(
        r#"{INSTANCES}
fn pair<A,B>(x:A,y:B) requires {{ Display<A>, Display<B> }} {{
    (Display.Show(x),Display.Show(y))
}}
fn swap<A,B>(x:A,y:B) requires {{ Display<A>, Display<B> }} {{
    pair(y,x)
}}
fn inferred(x,y) {{ (Display.Show(x),Display.Show(y)) }}
fn main() {{
    (pair(1,"s"),swap(1,"s"),pair(1,2),inferred("s",1)) given {{intd, strd}}
}}
"#
    );
    assert_eq!(run(&text), r#"(("int", "str"), ("str", "int"), ("int", "int"), ("str", "int"))"#);
}

#[test]
fn canonical_and_scoped_slots_coexist() {
    let text = format!(
        r#"{INSTANCES}
impl Display<Int> {{ Show(value) => "canonical" }}
impl Display<String> {{ Show(value) => "text" }}
fn pair<A,B>(x:A,y:B) requires {{ Display<A>, Display<B> }} {{
    (Display.Show(x),Display.Show(y))
}}
fn main() {{
    (pair(1,"s"),pair(1,"s") given strd,pair("s",1) given {{strd, intd}})
}}
"#
    );
    assert_eq!(run(&text), r#"(("canonical", "text"), ("canonical", "str"), ("str", "int"))"#);
}

#[test]
fn callable_slot_order_is_local_to_each_signature() {
    let text = format!(
        r#"{INSTANCES}
fn apply(f: fn(Int, String) -> (String, String) requires {{ Display<Int>, Display<String> }})
    requires {{ Display<String>, Display<Int> }} {{
    f(1, "s")
}}
fn reverse(i: Int, s: String) requires {{ Display<String>, Display<Int> }} {{
    (Display.Show(s), Display.Show(i))
}}
fn main() {{
    let f = fn(i: Int, s: String) {{ (Display.Show(s), Display.Show(i)) }}
    (apply(f), apply(reverse)) given {{intd, strd}}
}}
"#
    );
    assert_eq!(run(&text), r#"(("str", "int"), ("str", "int"))"#);
}

#[test]
fn reject_unknown_and_ambiguous_keys() {
    rejected(
        &format!(
            r#"{INSTANCES}
fn bad() requires {{ Display<Int>, Display<String> }} {{ Display.Show(true) }}
"#
        ),
        "No declared key matches Display<Bool>",
    );
    rejected(
        r#"
effect Default<T> = | Value -> T
fn bad() requires { Default<Int>, Default<String> } { Default.Value }
"#,
        "Several keys of Default",
    );
    rejected(
        r#"
effect Read<S -> T> = | Get(source: S) -> T
fn bad() requires { Read<Int, Int>, Read<Int, String> } { 0 }
"#,
        "type-mismatch",
    );
}

#[test]
fn equal_keys_share_the_last_installed_instance() {
    let text = format!(
        r#"{INSTANCES}
impl sequence() for Display<Int> {{
    mut n = 0
    Show(value) => {{
        n += 1
        "call {{n}}"
    }}
}}
fn pair<A,B>(x:A,y:B) requires {{ Display<A>, Display<B> }} {{
    (Display.Show(x), Display.Show(y))
}}
fn main() {{
    (pair(1,2),pair("s",3)) given {{intd, strd, sequence()}}
}}
"#
    );
    assert_eq!(run(&text), r#"(("call 1", "call 2"), ("str", "call 3"))"#);
}

#[test]
fn repeated_key_before_another_prerequisite_does_not_shift_slots() {
    let text = format!(
        r#"{INSTANCES}
effect Pair = | Both -> (String,String)
impl Pair requires {{ Display<Int>, Display<Int>, Display<String> }} {{
    Both => (Display.Show(1), Display.Show("s"))
}}
fn main() {{ Pair.Both given {{intd, strd}} }}
"#
    );
    assert_eq!(run(&text), r#"("int", "str")"#);
}

#[test]
fn repeated_abbreviated_keys_share_determined_types() {
    let text = r#"
fn size<S>(s:S) requires { Iterate<S>, Iterate<S> } {
    mut n=0
    for _ in s { n+=1 }
    n
}
fn main() { size([1,2]) }
"#;
    assert_eq!(run(text), "2");
}

#[test]
fn calls_within_a_recursion_group_route_by_the_callees_keys() {
    // Written layouts that list the keys in different orders.
    let written = format!(
        r#"{INSTANCES}
fn f(n: Int) -> String requires {{ Display<Int>, Display<String> }} {{
    if n == 0 {{ Display.Show("s") }} else {{ g(n) }}
}}
fn g(n: Int) -> String requires {{ Display<String>, Display<Int> }} {{
    if n > 5 {{ f(0) }} else {{ Display.Show(n) }}
}}
fn main() {{ (f(1), f(7), g(1), g(7)) given {{intd, strd}} }}
"#
    );
    assert_eq!(run(&written), r#"("int", "str", "int", "str")"#);
    // Inferred rows: the members share one layout.
    let inferred = format!(
        r#"{INSTANCES}
fn f(n: Int) -> String {{
    if n == 0 {{ Display.Show("s") }} else {{ g(n) }}
}}
fn g(n: Int) -> String {{
    if n > 5 {{ f(0) }} else {{ Display.Show(n) }}
}}
fn main() {{ (f(1), f(7), g(1), g(7)) given {{intd, strd}} }}
"#
    );
    assert_eq!(run(&inferred), r#"("int", "str", "int", "str")"#);
    // A written caller of an inferred member whose layout differs from its own.
    let mixed = format!(
        r#"{INSTANCES}
fn f(n: Int) -> String requires {{ Display<String>, Display<Int> }} {{
    if n == 0 {{ Display.Show("s") }} else {{ g(n) }}
}}
fn g(n: Int) -> String {{
    if n < 5 {{ Display.Show(n) }} else {{ f(0) }}
}}
fn main() {{ (f(1), f(7), g(1), g(7)) given {{intd, strd}} }}
"#
    );
    assert_eq!(run(&mixed), r#"("int", "str", "int", "str")"#);
}

#[test]
fn a_flexible_key_takes_the_one_declared_key_it_can_be() {
    let closure = r#"
effect Default<T> = | Value -> T
impl five() for Default<Int> { Value => 5 }
impl word() for Default<String> { Value => "w" }
fn outer() -> Int requires Default<Int> {
    let g = fn() requires Default<Int> { Default.Value }
    g() + 1
}
fn mixed() -> String requires { Default<String>, Default<Int> } {
    let g = fn() requires Default<Int> { Default.Value }
    let v = g()
    let w: String = Default.Value
    "{v} {w}"
}
fn main() { (outer(), mixed()) given {five(), word()} }
"#;
    assert_eq!(run(closure), r#"(6, "5 w")"#);
    let structural = r#"
effect Default<T> = | Value -> T
impl five() for Default<Int> { Value => 5 }
impl maybe() for Default<Int?> { Value => Some(7) }
fn pick() -> (Int, Bool) requires { Default<Int>, Default<Int?> } {
    let n: Int = Default.Value
    let present = match Default.Value {
        Some(_) => true
        None => false
    }
    (n, present)
}
fn main() { pick() given {five(), maybe()} }
"#;
    assert_eq!(run(structural), "(5, true)");
}

#[test]
fn reject_provision_keys_that_inference_makes_equal() {
    rejected(
        r#"
effect Default<T> = | Value -> T
impl constant<T>(v: T) for Default<T> { Value => v }
impl sequence() for Default<Int> {
    mut n = 0
    Value => {
        n += 1
        n
    }
}
fn main() -> Int {
    let run = fn(v) {
        let x: Int = Default.Value given {sequence(), constant(v)}
        x
    }
    run(7)
}
"#,
        "Two entries of this provision install Default<Int>",
    );
    rejected(
        r#"
effect Default<T> = | Value -> T
impl constant<T>(v: T) for Default<T> { Value => v }
impl five() for Default<Int> { Value => 5 }
fn pick<T>(v: T) -> Int {
    (fn() { 0 })() given {five(), constant(v)}
}
"#,
        "Two entries of this provision install Default with keys that are not known to differ",
    );
}

#[test]
fn a_callback_may_need_a_subset_of_its_parameters_instances() {
    let text = format!(
        r#"{INSTANCES}
fn apply(f: fn(Int, String) -> String requires {{ Display<Int>, Display<String> }})
    requires {{ Display<Int>, Display<String> }} {{
    f(1, "s")
}}
fn only_text(i: Int, s: String) requires Display<String> {{ Display.Show(s) }}
fn main() {{
    let g = fn(i: Int, s: String) {{ Display.Show(s) }}
    (apply(only_text), apply(g)) given {{intd, strd}}
}}
"#
    );
    assert_eq!(run(&text), r#"("str", "str")"#);
}

#[test]
fn two_loops_over_different_sources_use_their_own_iterate() {
    let text = r#"
fn both<A, B>(a: A, b: B) -> (Int, Int) requires { Iterate<A, Int>, Iterate<B, String> } {
    mut n = 0
    for x in a { n += x }
    mut m = 0
    for s in b { m += 1 }
    (n, m)
}
fn main() { both([1, 2, 3], ["a", "b"]) }
"#;
    assert_eq!(run(text), "(6, 2)");
}

#[test]
fn a_closure_calls_an_inferred_member_of_its_group_by_key() {
    let program = |closure: &str| {
        format!(
            r#"{INSTANCES}
impl boold() for Display<Bool> {{ Show(value) => "bool" }}
impl intd2() for Display<Int> {{ Show(value) => "INT" }}
fn f(n: Int) -> String requires {{ Display<Int>, Display<String> }} {{
    let k = {closure}
    if n == 0 {{ Display.Show("s") }} else {{ k(n) given boold }}
}}
fn g(n: Int) -> String {{
    if n > 5 {{ f(0) }} else {{ Display.Show(n) }}
}}
fn main() {{ (f(1), f(7), g(1), g(7)) given {{intd, strd}} }}
"#
        )
    };
    // The closure lists the callee's keys in another order.
    let reordered = program("fn(m: Int) requires { Display<String>, Display<Int> } { g(m) }");
    assert_eq!(run(&reordered), r#"("int", "str", "int", "str")"#);
    // An extra key before the callee's, in either order.
    for keys in [
        "Display<Bool>, Display<Int>, Display<String>",
        "Display<Bool>, Display<String>, Display<Int>",
    ] {
        let extra = program(&format!(
            "fn(m: Int) requires {{ {keys} }} {{\n        let b = Display.Show(true)\n        let r = g(m)\n        \"{{b}}/{{r}}\"\n    }}"
        ));
        assert_eq!(run(&extra), r#"("bool/int", "bool/str", "int", "str")"#);
    }
    // One key from an installation around the call, the other from the closure.
    let installed = program("fn(m: Int) requires Display<String> { g(m) given intd2 }");
    assert_eq!(run(&installed), r#"("INT", "str", "int", "str")"#);
    // An inferred closure whose own requests already have the callee's keys.
    let inferred = program(
        "fn(m: Int) {\n        let a = Display.Show(\"x\")\n        let b = Display.Show(1)\n        let r = g(m)\n        \"{a}{b}{r}\"\n    }",
    );
    assert_eq!(run(&inferred), r#"("strintint", "strintstr", "int", "str")"#);
    // A key the closure has no slot for is still rejected.
    rejected(
        &program("fn(m: Int) { g(m) }"),
        "it needs Display<Int>, which the closure neither requires nor installs around the call",
    );
}

const POLYMORPHIC: &str =
    include_str!("../../../conformance/extensions/cases/generics/effect-parameters.telos");

#[test]
fn effect_arguments_preserve_scoped_evidence() {
    let program = format!(
        r#"{POLYMORPHIC}
impl local() for Reader<String> {{ Read => "local" }}
fn main() {{
    let r: Effect<Reader<String>, String> = Effect<Reader<String>>.Read
    (execute(r), execute(r) given local(), execute(r)) given word()
}}"#
    );
    assert_eq!(run(&program), r#"("hello", "local", "hello")"#);
}

#[test]
fn effect_arguments_check_missing_and_ambiguous_evidence() {
    rejected(
        &format!(
            "{POLYMORPHIC}\nfn main() requires {{}} {{ execute(Effect<Workspace>.Read(\"x\")) }}"
        ),
        "requires Workspace outside its declared requirements",
    );
    rejected(
        &format!(
            r#"{POLYMORPHIC}
impl plain() for Model<Workspace> {{
    Generate => Request(Effect<Workspace>.Read("x"))
}}
fn main() {{ agent() given {{ model(), plain(), project() }} }}"#
        ),
        "Several keys of Model",
    );
}

#[test]
fn applied_effects_are_nominal_model_keys() {
    let program = format!(
        r#"{POLYMORPHIC}
impl reading() for Model<Reader<String>> {{
    Generate => Request(Effect<Reader<String>>.Read)
}}
fn main() {{ agent() given {{ word(), reading() }} }}"#
    );
    assert_eq!(run(&program), r#""hello""#);
}

#[test]
fn local_binding_keeps_the_effect_parameter() {
    let program = format!(
        r#"{POLYMORPHIC}
fn main() {{
    let run = execute
    run(Effect<Workspace>.Read("local")) given project()
}}"#
    );
    assert_eq!(run(&program), r#""local""#);
}

const PACKED: &str =
    include_str!("../../../conformance/extensions/cases/descriptions/packed.telos");

#[test]
fn packed_requests_recover_only_the_matched_answer() {
    assert_eq!(run(PACKED), r#"("read notes", "written")"#);
    for (extra, message) in [
        (
            "fn forge(r: Effect<Workspace>) -> Effect<Workspace, String> { r }",
            "expected Effect<Workspace, String>",
        ),
        ("fn leak(r: Effect<Workspace>) { Effect.perform(r) }", "answer type is hidden"),
        (
            "fn partial(r: Effect<Workspace>) { match r { Workspace.Read(_) => 0 } }",
            "does not cover Workspace.Write",
        ),
        (
            r#"fn wrong(r: Effect<Workspace>) {
                match r {
                    Workspace.Read(_) as x => perform_encoded(x, fn(n: Int) { "bad" })
                    _ => ""
                }
            }"#,
            "Argument 2 of perform_encoded: expected String, found Int",
        ),
        ("fn widen(r: Effect<Workspace>) -> Effect<Reader> { r }", "expected Effect<Reader>"),
        (
            "fn different(r: Effect<Workspace>) { match r { Reader.Read(_) => 1 } }",
            "Request pattern",
        ),
    ] {
        rejected(&format!("{PACKED}\n{extra}"), message);
    }
}

#[test]
fn packing_preserves_the_selected_interface_and_scope() {
    let src = PACKED.replace("fn main()", "fn example()");
    let program = format!(
        r#"{src}
impl denied() for Workspace {{
    Read(path) => "denied"
    Write(value) => ()
}}
fn main() {{
    let r = requests()[0]
    (observe(r), observe(r) given denied(), observe(r)) given approved()
}}"#
    );
    assert_eq!(run(&program), r#"("read notes", "denied", "read notes")"#);
    rejected(
        &format!(
            r#"{src}
impl narrow() for Reader {{ Read(path) => path }}
fn main() requires {{}} {{ observe(requests()[0]) given narrow() }}"#
        ),
        "requires Workspace",
    );
}

#[test]
fn packing_keeps_generic_keys_and_works_through_type_parameters() {
    let src = r#"
effect Reader<T> = | Read -> T | Clear -> Unit
impl number() for Reader<Int> { Read => 42
    Clear => () }
fn pack<F, A>(r: Effect<F, A>) -> Effect<F> { r }
fn get(r: Effect<Reader<Int>>) -> Int requires Reader<Int> {
    match r {
        Reader.Read as x => Effect.perform(x)
        Reader.Clear as x => { Effect.perform(x)
            0 }
    }
}
fn main() { get(pack(Effect<Reader<Int>>.Read)) given number() }
"#;
    assert_eq!(run(src), "42");
    rejected(&format!("{src}\nfn bad(r: Effect<Reader<String>>) {{ get(r) }}"), "Reader<Int>");
}

#[test]
fn packed_arguments_are_evaluated_once_and_dispatch_is_delayed() {
    let src = r#"
effect Counter = | Next -> Int
effect Logger = | Log(n: Int) -> Int
impl count() for Counter {
    mut i = 0
    Next => { i = i + 1
        i }
}
impl log() for Logger { Log(n) => n }
fn main() {
    {
        let r: Effect<Logger> = Effect<Logger>.Log(Counter.Next)
        match r {
            Logger.Log(_) as x => (Effect.perform(x), Effect.perform(x), Counter.Next) given log()
        }
    } given count()
}
"#;
    assert_eq!(run(src), "(1, 1, 2)");
}

#[test]
fn named_codec_uses_canonical_and_scoped_implementations() {
    assert_eq!(
        run(r#"
effect Database = put(key: String, value: String) -> String
effect Codec<T> =
    | encode(value: T) -> String
    | decode(input: String) -> T?

impl Codec<Bool> {
    encode(value) => if value { "true" } else { "false" }
    decode(input) => match input {
        "true" => Some(true)
        "false" => Some(false)
        _ => None
    }
}

impl digits() for Codec<Bool> {
    encode(value) => if value { "1" } else { "0" }
    decode(input) => match input {
        "1" => Some(true)
        "0" => Some(false)
        _ => None
    }
}

impl preview() for Database { put(key, value) => "{key}={value}" }

fn save<T>(key: String, value: T) -> String
    requires { db: Database, codec: Codec<T> } {
    db.put(key, codec.encode(value))
}

fn main() {
    (save("active", true), save("active", true) given digits()) given preview()
}
"#),
        r#"("active=true", "active=1")"#
    );
    rejected(
        r#"
type Codec<T> = { encode: fn(T) -> String requires {} }
fn serialize<T>(v: T) requires codec: Codec<T> { codec.encode(v) }
"#,
        "not an effect",
    );
}

#[test]
fn lowercase_operations_and_record_fields_are_distinct() {
    assert_eq!(
        run(r#"
effect Store = | get(key: String) -> String
impl real() for Store { get(key) => "real {key}" }
impl fake() for Store { get(key) => "fake {key}" }
fn read() requires db: Store {
    let record = { get: fn(key: String) { "field {key}" } }
    (db.get("x"), Store.get("y"), record.get("z")) given fake()
}
fn main() { read() given real() }
"#),
        r#"("real x", "fake y", "field z")"#
    );
}

#[test]
fn lowercase_requests_support_description_matching_and_perform() {
    assert_eq!(
        run(r#"
effect Reader = | read -> Int
impl number() for Reader { read => 42 }
fn get(r: Effect<Reader>) -> Int requires Reader {
    match r { Reader.read as x => Effect.perform(x) }
}
fn main() { get(Effect<Reader>.read) given number() }
"#),
        "42"
    );
}

#[test]
fn named_receivers_distinguish_generic_instances() {
    assert_eq!(
        run(r#"
effect Reader<T> = | Read -> T
impl num() for Reader<Int> { Read => 42 }
impl word() for Reader<String> { Read => "hi" }
fn pair() requires { a: Reader<Int>, b: Reader<String> } { (a.Read, b.Read) }
fn main() { pair() given { num(), word() } }
"#),
        r#"(42, "hi")"#
    );
}

#[test]
fn incoming_receiver_cannot_escape() {
    rejected(
        "effect Db = | Read -> Int\nfn leak() requires db: Db { db }",
        "retains the incoming requirement",
    );
}

#[test]
fn label_equal_checks_the_remainder() {
    assert_eq!(
        run(r#"
effect Equal<T> = equal(a: T, b: T) -> Bool
impl Equal<Int> { equal(a,b) => a == b }
impl Equal<String> { equal(a,b) => a == b }
impl Equal<{}> { equal(a,b) => true }
impl<k, T, R> Equal<{ [k]: T, ..R }> requires { field: Equal<T>, rest: Equal<{ ..R }> } {
    equal(a,b) => {
        let { [k]: x, ..xs } = a
        let { [k]: y, ..ys } = b
        field.equal(x, y) && rest.equal(xs, ys)
    }
}
fn main() {
    let a = { name: "Justin", age: 32 }
    (Equal.equal(a, a), Equal.equal(a, { age: 32, name: "Other" }))
}
"#),
        r#"(true, false)"#
    );
}

#[test]
fn label_split_and_rebuild() {
    assert_eq!(
        run(r#"
fn split<k, T, R>(value: { [k]: T, ..R }) -> (String, T, { ..R }) {
    let { [k]: head, ..tail } = value
    (k, head, tail)
}
fn rebuild<k, T, R>(value: { [k]: T, ..R }) -> { [k]: T, ..R } {
    let { [k]: head, ..tail } = value
    { [k]: head, ..tail }
}
fn main() {
    let a = { name: "Justin", age: 32 }
    (split(a), split({ z: true }), rebuild(a))
}
"#),
        r#"(("age", 32, { name: "Justin" }), ("z", true, {}), { age: 32, name: "Justin" })"#
    );
}

#[test]
fn label_display_reuses_structural_instances() {
    assert_eq!(
        run(r#"
effect Display<T> = display(value:T) -> String
impl Display<Int> { display(n) => "{n}" }
impl Display<String> { display(s) => s }
impl Display<{}> { display(x) => "" }
impl<k,T,R> Display<{ [k]: T, ..R }> requires { field: Display<T>, rest: Display<{ ..R }> } {
    display(record) => {
        let { [k]: x, ..xs } = record
        let here = field.display(x)
        let more = rest.display(xs)
        "{k}={here};{more}"
    }
}
fn main() { Display.display({ name:"Justin", age:32, more:{ x:42, y:7 } }) }
"#),
        r#""age=32;more=x=42;y=7;;name=Justin;""#
    );
}

#[test]
fn label_projection() {
    assert_eq!(
        run(r#"
fn get<k,T,R>(x: { [k]: T, ..R }) -> T { x[k] }
fn main() { (get({z:true, b:1}), get({a:"hi"})) }
"#),
        r#"(1, "hi")"#
    );
}

#[test]
fn labels_require_nonempty_closed_records_and_disjoint_heads() {
    rejected(
        "fn head<k,T,R>(r: { [k]: T, ..R }) { r[k] }\nfn main(){ head({a: 1}) }\nfn bad<R>(r:{ ..R }) { head(r) }",
        "closed, nonempty",
    );
    rejected("fn bad() { { [k]: 1 } }", "label must be determined");
    rejected("fn bad<k,T>(r:{ [k]: T }) { { [j]: 1 } }", "Expected label");
    rejected("fn bad<T>(r:{ [k]: T }) { 1 }", "Undeclared label");
    rejected(
        r#"
effect Size<T> = size(x: T) -> Int
impl Size<{ x: Int }> { size(x) => 1 }
impl<k,T,R> Size<{ [k]: T, ..R }> { size(x) => 2 }
"#,
        "overlaps",
    );
}

#[test]
fn labels_drive_a_userland_codec_round_trip() {
    assert_eq!(
        run(r#"
type Wire = | Num(Int) | Field(String, Wire, Wire) | End
error Invalid
effect Codec<T> =
    | encode(value: T) -> Wire
    | decode(wire: Wire) -> Result<T, Invalid>
impl Codec<Int> {
    encode(x) => Num(x)
    decode(wire) => match wire {
        Num(n) => Ok(n)
        _ => Err(Invalid)
    }
}
impl Codec<{}> {
    encode(x) => End
    decode(wire) => match wire {
        End => {
            let { x, ..empty } = { x: 1 }
            Ok(empty)
        }
        _ => Err(Invalid)
    }
}
impl<k,T,R> Codec<{ [k]: T, ..R }> requires { field: Codec<T>, rest: Codec<{ ..R }> } {
    encode(record) => {
        let { [k]: x, ..xs } = record
        Field(k, field.encode(x), rest.encode(xs))
    }
    decode(wire) => match wire {
        Field(key, x, xs) if key == k => {
            let first = field.decode(x)!
            let others = rest.decode(xs)!
            Ok({ [k]: first, ..others })
        }
        _ => Err(Invalid)
    }
}
fn roundtrip<T>(x: T) requires codec: Codec<T> {
   codec.decode(codec.encode(x))
}
fn main() { roundtrip({z:7,b:{n:4}}) }
"#),
        "Ok({ b: { n: 4 }, z: 7 })"
    );
}

#[test]
fn member_labels_specialize_payloads_across_spread_unions() {
    let text = r#"
effect Display<T> = | display(value: T) -> String
impl Display<Int> { display(n) => "int" }
impl Display<String> { display(s) => "str" }
impl Display<(Int, String)> { display(pair) => "pair" }
impl Display<Unit> { display(x) => "unit" }
type Base<T> = | Stop(T) | Move(Int, String)
type Event = | ..Base<Int> | Start | Text(String)
fn inspect(e: Event) {
    match e {
        [k](payload) => (k, Display.display(payload))
    }
}
fn main() { (inspect(Start), inspect(Stop(2)), inspect(Move(1,"a")), inspect(Text("t"))) }
"#;
    assert_eq!(
        run(text),
        r#"(("Start", "unit"), ("Stop", "int"), ("Move", "pair"), ("Text", "str"))"#
    );
}

#[test]
fn member_labels_respect_guards_and_explicit_cases() {
    let text = r#"
type Event = | Start | Stop(Int) | Move(Int)
fn inspect(e: Event) {
    match e {
        Start => 0
        [tag](n) if tag == "Stop" => n + 1
        [tag](n) => n
    }
}
fn main() { (inspect(Start), inspect(Stop(2)), inspect(Move(4))) }
"#;
    assert_eq!(run(text), "(0, 3, 4)");
    rejected(&text.replace("        [tag](n) => n", ""), "does not cover");
    rejected(&text.replace("Start => 0", ""), "expected");
    rejected(&text.replace("[tag](n)", "[tag](tag)"), "distinct names");
    rejected("fn bad(x: Int) { match x { [k] => k } }", "known tagged union");
}

#[test]
fn operation_labels_inspect_without_performing_and_filter_fixed_answers() {
    let text = r#"
effect Reader<T> = | read(key: String) -> T | reset -> Unit
fn name(e: Effect<Reader<Int>>) requires {} {
    match e { [k] => k }
}
fn key(e: Effect<Reader<Int>, Int>) -> String requires {} {
    match e { [k](arg) => arg }
}
fn main() { (name(Effect<Reader<Int>>.read("key")), name(Effect<Reader<Int>>.reset), key(Effect<Reader<Int>>.read("x"))) }
"#;
    assert_eq!(run(text), r#"("read", "reset", "x")"#);
}

#[test]
fn operation_label_alias_retains_the_answer_and_permission() {
    let text = r#"
effect Store = | read(key: String) -> Int | reset -> Unit
impl db() for Store { read(key) => 42
    reset => () }
fn perform(e: Effect<Store>) -> String requires Store {
    match e {
        [k] as request => {
            let _ = Effect.perform(request)
            k
        }
    }
}
fn main() { (perform(Effect<Store>.read("key")), perform(Effect<Store>.reset)) given db() }
"#;
    assert_eq!(run(text), r#"("read", "reset")"#);
    rejected(&text.replace("let _ =", "let answer: Int ="), "expected Int");
    rejected(&text.replace("requires Store", "requires {}"), "Store");
}

#[test]
fn operation_labels_include_inherited_operations_and_nest() {
    let text = r#"
effect Reader = | read(key: String) -> String
effect Store = | ..Reader | clear -> Unit
type Event = | Start | Stop
fn pair(r: Effect<Store>, e: Event) requires {} {
    match r {
        [operation] => match e { [tag] => (operation, tag) }
    }
}
fn main() { (pair(Effect<Store>.read("x"), Start), pair(Effect<Store>.clear, Stop)) }
"#;
    assert_eq!(run(text), r#"(("read", "Start"), ("clear", "Stop"))"#);
}

#[test]
fn operation_labels_preserve_a_polymorphic_answer_index() {
    let text = r#"
effect DB = | read(key: String) -> Int | reset -> Unit
impl db() for DB { read(key) => 42
    reset => () }
fn dispatch<A>(e: Effect<DB, A>) -> A requires DB {
    match e { [k] as request => Effect.perform(request) }
}
fn main() { (dispatch(Effect<DB>.read("key")), dispatch(Effect<DB>.reset)) given db() }
"#;
    assert_eq!(run(text), "(42, ())");
}

#[test]
fn operation_rows_compose_with_named_record_rows() {
    let text = r#"
effect Names<T> = | names -> String
effect Protocol<F> = | schema -> String
effect Store = | write(z: Int, a: String) -> Bool | clear -> Unit
impl Names<{}> { names => "" }
impl<k,T,R> Names<{ [k]: T, ..R } as U> requires rest: Names<R> {
    names => "{k},{rest.names}"
}
impl Protocol<{}> { schema => "" }
impl<k,P,A,R> Protocol<{ [k](P) -> A, ..R } as F>
    requires { params: Names<P>, rest: Protocol<R> } {
    schema => "{k}({params.names}){rest.schema}"
}
fn schema() -> String requires p: Protocol<Store> { p.schema }
fn main() { schema() }
"#;
    assert_eq!(run(text), r#""clear()write(a,z,)""#);
}

#[test]
fn variant_row_construction_preserves_arity_and_alias() {
    let text = r#"
effect Copy<T> = | copy(x:T) -> T
type Event = | Zebra(Int) | Alpha | Jump(Int,String)
impl Copy<Never> { copy(x) => x }
impl<k,T,R> Copy<{ [k](T), ..R } as U> requires rest: Copy<R> {
    copy(value) => match value {
        [k](x) => { let v: U = [k](x)
            v }
        ..other => rest.copy(other)
    }
}
fn main() { (Copy.copy(Alpha), Copy.copy(Jump(1,"abc")), Copy.copy(Zebra(3))) }
"#;
    for construct in ["[k](x)", "U.[k](x)", "{ let make = U.[k]\n make(x) }"] {
        let program = text.replace("let v: U = [k](x)", &format!("let v: U = {construct}"));
        assert_eq!(run(&program), r#"(Alpha, Jump(1, "abc"), Zebra(3))"#);
    }
}

#[test]
fn variant_payload_and_remainder_choose_distinct_implementations() {
    let text = r#"
effect Show<T> = | show(x:T) -> String
type Event = | Foo(Int) | Bar(String)
impl Show<Never> { show(x) => "" }
impl Show<Int> { show(i) => "{i}" }
impl Show<String> { show(x) => x }
impl<k,T,R> Show<{ [k](T), ..R }> requires { payload: Show<T>, rest: Show<R> } {
    show(value) => match value {
        [k](x) => payload.show(x)
        ..other => rest.show(other)
    }
}
fn main() { (Show.show(Foo(42)), Show.show(Bar("ok"))) }
"#;
    assert_eq!(run(text), r#"("42", "ok")"#);
}

#[test]
fn inherited_request_reconstruction_keeps_the_original_interface() {
    let text = r#"
effect Reader<T> = | read(key: T) -> Int
effect Store = | ..Reader<String> | clear -> Unit
effect Copy<F> = | copy(x: Effect<F>) -> Effect<F>
impl Copy<{}> { copy(x) => x }
impl<k,P,A,R> Copy<{ [k](P) -> A, ..R } as F> requires rest: Copy<R> {
    copy(value) => match value {
        [k](x) => Effect<F>.[k](x)
        ..other => rest.copy(other)
    }
}
fn copy(r: Effect<Store>) -> Effect<Store> requires c: Copy<Store> { c.copy(r) }
fn main() { match copy(Effect<Store>.read("ok")) {
    Store.read(key) => key
    Store.clear => "-"
} }
"#;
    let indirect = text.replace("Effect<F>.[k](x)", "{ let make = Effect<F>.[k]\n make(x) }");
    assert_eq!(run(&indirect), r#""ok""#);
    assert_eq!(run(text), r#""ok""#);
}

#[test]
fn computed_operations_construct_without_dispatch() {
    let text = r#"
effect Gen<T> = | gen -> T
effect Store = | write(path: String, value: Int) -> Unit | clear -> Unit
impl Gen<{}> { gen => { ..none() } }
fn none() { let { dummy, ..empty } = { dummy: 1 }
    empty }
impl Gen<{ path: String, value: Int }> { gen => { path: "ok", value: 42 } }
effect Build<F> = | build(name:String) -> Effect<F>?
impl Build<{}> { build(name) => None }
impl<k,P,A,R> Build<{ [k](P) -> A, ..R } as F> requires { params: Gen<P>, rest: Build<R> } {
    build(name) => if name == k { Some(Effect<F>.[k](params.gen)) } else { rest.build(name) }
}
fn build(n: String) -> Effect<Store>? requires b: Build<Store> { b.build(n) }
fn check(n: String) -> String requires {} {
    match build(n) {
        Some(request) => match request {
            Store.write(path, value) => "{path}={value}"
            Store.clear => "cleared"
        }
        None => "unknown"
    }
}
fn main() { (check("clear"), check("write"), check("other")) }
"#;
    assert_eq!(run(text), r#"("cleared", "ok=42", "unknown")"#);
}

#[test]
fn variant_enumeration_uses_sorted_labels() {
    let text = r#"
effect Names<T> = | names -> String
type Event = | Zebra(Int) | Alpha | Jump(Int,String)
impl Names<Never> { names => "" }
impl<k,T,R> Names<{ [k](T), ..R } as U> requires rest: Names<R> {
    names => "{k},{rest.names}"
}
fn names<T>(x: T) -> String requires n: Names<T> { n.names }
fn main() { names(Alpha) }
"#;
    assert_eq!(run(text), r#""Alpha,Jump,Zebra,""#);
}

#[test]
fn invalid_row_patterns_and_forged_payloads_are_rejected() {
    let src = r#"
type Message = | Text(String) | Other
effect Copy<T> = | copy(x: T) -> T
impl<k,T,R> Copy<{ [k](T), ..R } as U> {
    copy(value) => match value {
        [k](x) => [k](x)
        ..tail => value
    }
}
fn main() { Copy.copy(Text("ok")) }
"#;
    assert_eq!(run(src), r#"Text("ok")"#);
    rejected(&src.replace("as U", "as T"), "alias must be fresh");
    rejected(&src.replace("..R", "..T"), "distinct declared");
    rejected(&src.replace("=> [k](x)", "=> [k](42)"), "expected");
    rejected(&src.replace("[k](x) =>", "[k](x) if false =>"), "unguarded selected member");
    rejected(&src.replace("=> [k](x)", "=> [k](x,x)"), "one payload");
}

#[test]
fn operation_rows_preserve_inherited_answer_types() {
    let text = r#"
effect Kind<T> = | kind -> String
impl Kind<Int> { kind => "int" }
impl Kind<Unit> { kind => "unit" }
effect Reader<T> = | read(key:String) -> T
effect Store = | ..Reader<Int> | clear -> Unit
effect Protocol<F> = | schema -> String
impl Protocol<{}> { schema => "" }
impl<k,P,A,R> Protocol<{ [k](P) -> A, ..R } as F>
    requires { answer: Kind<A>, rest: Protocol<R> } {
    schema => "{k}={answer.kind},{rest.schema}"
}
fn schema() -> String requires p: Protocol<Store> { p.schema }
fn main() { schema() }
"#;
    assert_eq!(run(text), r#""clear=unit,read=int,""#);
}

const OPEN_REQUEST: &str = r#"
effect Store = | read(key: String) -> Int | reset -> Unit | count -> Int
impl db() for Store {
    read(key) => 42
    reset => ()
    count => 3
}
effect Codec<T> = | encode(x:T) -> String
impl Codec<Int> { encode(i) => "{i}" }
impl Codec<Unit> { encode(u) => "unit" }
impl custom() for Codec<Int> { encode(i) => "custom" }
fn encode<F>(e: Effect<F>) -> String {
    match e { [k] as request => Codec.encode(Effect.perform(request)) }
}
fn execute<G>(e: Effect<G>) { encode(e) }
"#;

#[test]
fn conditional_answers_forward_and_keep_scoped_evidence() {
    let text = format!(
        "{OPEN_REQUEST}{}",
        r#"
fn main() requires {} {
    (execute(Effect<Store>.read("key")), execute(Effect<Store>.reset),
     execute(Effect<Store>.count) given custom()) given db()
}
"#
    );
    assert_eq!(run(&text), r#"("42", "unit", "custom")"#);
    let program = load(&Source::new("open.telos", &text).expect("source")).expect("loads");
    let sig = &program.report().signatures["execute"];
    assert_eq!(sig.requires, ["Codec", "G"]);
    let row = sig.member_row.as_ref().expect("conditional row");
    assert!(row.packed);
    assert_eq!(row.parameter, 0);
    assert_eq!(row.instances, ["Codec<Answer>"]);
    assert!(program.report().signatures["main"].requires.is_empty());
    assert!(program.signature("#members:execute:G:Store").is_err());
}

#[test]
fn conditional_answers_cover_even_unperformed_cases() {
    let text = format!(
        "{OPEN_REQUEST}{}",
        r#"
fn main() requires {} { execute(Effect<Store>.count) given db() }
"#
    );
    rejected(&text.replace("impl Codec<Unit> { encode(u) => \"unit\" }", ""), "requires Codec");
    rejected(
        &text.replace("-> String {\n    match", "-> String requires F {\n    match"),
        "for each member",
    );
    rejected(
        &text.replace("Codec.encode(Effect.perform(request))", "Effect.perform(request) + 1"),
        "Answer",
    );
}

#[test]
fn inspecting_open_requests_does_not_grant_or_require_dispatch() {
    let text = r#"
effect A = | get(x: Int) -> Bool
effect B = | get(x: String) -> Int
effect Show<T> = | show(x:T) -> String
impl Show<Int> { show(i) => "{i}" }
impl Show<String> { show(x) => x }
fn inspect<F>(r: Effect<F>) -> String { match r { [k](args) => Show.show(args) } }
fn main() requires {} { (inspect(Effect<A>.get(7)),inspect(Effect<B>.get("b"))) }
"#;
    assert_eq!(run(text), r#"("7", "b")"#);
}

#[test]
fn open_variants_preserve_generic_keys_and_scoped_overrides() {
    let text = r#"
type Event<A> = | Foo(A) | Bar(String)
effect Show<T> = | show(x:T) -> String
impl Show<Int> { show(i) => "{i}" }
impl Show<String> { show(x) => x }
impl special() for Show<Int> { show(i) => "override" }
fn display<T>(value:T) -> String { match value { [k](payload) => Show.show(payload) } }
fn main() { (display(Foo(2)),display(Foo("hey")),display(Foo(3)) given special()) }
"#;
    assert_eq!(run(text), r#"("2", "hey", "override")"#);
    rejected(&text.replace("display(Foo(2))", "display(2)"), "Expected a tagged union");
    rejected("fn leak<T>(x:T) { match x { [k](p) => p } }", "cannot escape");
    rejected("fn name<T>(x:T) { match x { [k] if false => k } }", "unguarded");
    rejected("fn name<T>(x:T) { match x { [k] => k } }\nfn bad() { name }", "directly");
}

#[test]
fn calls_inside_expanded_arms_use_their_own_families() {
    let text = r#"
type First = | A(Int)
type Second = | B(Bool)
type Both = | Left(First) | Right(Second)
fn name<T>(x:T) -> String { match x { [k] => k } }
fn inner(x:Both) -> String { match x { [k](payload) => name(payload) } }
fn main() { (inner(Left(A(1))),inner(Right(B(true)))) }
"#;
    assert_eq!(run(text), r#"("A", "B")"#);
}

#[test]
fn structural_interfaces_infer_argument_prerequisites() {
    let text = r#"
effect Source = | query(id: Int) -> String | key(name: String) -> Bool
effect Show<T> = | show(x:T) -> String
effect Inspect<F> = | inspect(e: Effect<F>) -> String
impl Show<Int> { show(i) => "{i}" }
impl Show<String> { show(x) => x }
impl<k,P,A,R> Inspect<{ [k](P) -> A, ..R }> {
  inspect(e) => match e { [label](args) => Show.show(args) }
}
fn inspect(e: Effect<Source>) -> String requires i: Inspect<Source> { i.inspect(e) }
fn main() { (inspect(Effect<Source>.query(1)),inspect(Effect<Source>.key("key"))) }
"#;
    assert_eq!(run(text), r#"("1", "key")"#);
}

#[test]
fn structural_variants_infer_decreasing_prerequisites() {
    let text = r#"
type Event = | Foo(Int) | Bar(String)
effect Show<T> = | show(x:T) -> String
impl Show<Int> { show(i) => "{i}" }
impl Show<String> { show(x) => x }
impl special() for Show<Int> { show(i) => "override" }
impl<k,T,R> Show<{ [k](T), ..R }> { show(value) => match value { [tag](payload) => Show.show(payload) } }
fn main() { (Show.show(Foo(2)),Show.show(Bar("hey")),Show.show(Foo(3)) given special()) }
"#;
    assert_eq!(run(text), r#"("2", "hey", "override")"#);
    rejected(&text.replace("Show.show(payload)", "Show.show(value)"), "does not terminate");
}

#[test]
fn structural_interfaces_infer_dispatch_and_answer_evidence() {
    let text = r#"
effect Source = | query(id: Int) -> String | key(name: String) -> Bool
effect Show<T> = | show(x:T) -> String
effect Inspect<F> = | inspect(e: Effect<F>) -> String
impl Show<Bool> { show(i) => "bool" }
impl Show<String> { show(x) => x }
impl<k,P,A,R> Inspect<{ [k](P) -> A, ..R }> {
  inspect(e) => match e { [label] as request => Show.show(Effect.perform(request)) }
}
fn inspect(e: Effect<Source>) -> String requires i: Inspect<Source> { i.inspect(e) }
impl source() for Source { query(id) => "q"
    key(name) => true }
fn main() { (inspect(Effect<Source>.query(1)),inspect(Effect<Source>.key("key"))) given source() }
"#;
    assert_eq!(run(text), r#"("q", "bool")"#);
}

#[test]
fn typed_constructor_paths() {
    let source = r#"
type Item<T> = | Entry(T) | Empty
type Boxed<T> = Item<T>
type Number = Boxed<Int>
effect Db = | Get(key: String) -> Int | Count -> Int | Clear -> Unit
type Query = Effect<Db, Int>
impl db() for Db { Get(key) => 7
 Count => 42
 Clear => () }
fn build<T>(make: fn(String) -> T) -> T { make("foo") }
fn main() {
    let make = Boxed<Int>.Entry
    let req = build(Query.Get)
    let count = Effect<Db>.Count
    (make(3), Number.Empty, Option<Int>.Some(1), Option<Int>.None, Effect.perform(req), Effect.perform(count)) given db()
}
"#;
    assert_eq!(run(source), "(Entry(3), Empty, Some(1), None, 7, 42)");
}
#[test]
fn explicit_interface_chooses_instance() {
    let source = r#"
effect Store<T> = | Get(key: String) -> T
type Query<T> = Effect<Store<T>>
impl nums() for Store<Int> { Get(key) => 1 }
impl strings() for Store<String> { Get(key) => "ok" }
fn main() {
    let get = Query<Int>.Get
    let a = get("a")
    let b = Effect<Store<String>>.Get("b")
    (Effect.perform(a), Effect.perform(b)) given { nums(), strings() }
}
"#;
    assert_eq!(run(source), r#"(1, "ok")"#);
}

#[test]
fn constructor_types_filter_members_and_preserve_payloads() {
    let declarations = r#"
effect Db = | Find(key: String) -> Int | Clear -> Unit
type Reads = Effect<Db, Int>
type Data<T> = | Value(T)
type Text = Data<String>
"#;
    for (expr, diagnostic) in [
        ("Reads.Clear", "expected Int"),
        ("Effect<Db, String>.Find", "expected String"),
        ("Effect<Db>.Missing", "no operation"),
        ("Data<Int>.Value(false)", "expected Int"),
        ("Text.Value(42)", "expected String"),
        ("Option<Int>.Some(false)", "expected Int"),
        ("Option<Int>.Find", "no constructor"),
        ("describe Db.Clear", "Expected"),
    ] {
        rejected(&format!("{declarations}\nfn main() {{ {expr} }}"), diagnostic);
    }
}

#[test]
fn map_and_nested_aliases_are_pure() {
    let text = r#"
effect Db = | Get(key: String) -> Int
type Request<F> = Effect<F>
type Lookup = Request<Db>
type Box<T> = | Item(T)
type Message<T> = | ..Box<T> | Done
error Missing
type Answer = Result<Int, Missing>
fn read(request: Effect<Db, Int>) -> String {
    match request { Db.Get(key) => key }
}
fn main() requires {} {
    let requests = ["a", "b"] |> List.map(Lookup.Get)
    let make = Message<Int>.Item
    let describe = 3
    (requests |> List.map(read), make(describe), Answer.Ok(1), Answer.Err(Missing))
}
"#;
    assert_eq!(run(text), r#"(["a", "b"], Item(3), Ok(1), Err(Missing))"#);
}

#[test]
fn result_paths_capture_and_constrain_errors() {
    let prefix = "error A\nerror B\ntype Response = Result<Int, A>\n";
    for make in ["Response.Err", "Result<Int, A>.Err"] {
        let main = format!("{prefix}fn main() {{ let make = {make}\nlet item = make(A)\n42 }}");
        assert_eq!(run(&main), "42");
        rejected(&main.replace("make(A)", "make(B)"), "B");
        rejected(&format!("{prefix}fn main() {{ {make}(B) }}"), "B");
    }
}

const CALLBACK_ROWS: &str = r#"
effect Show<T> = | show(value: T) -> String
impl Show<Int> { show(n) => "{n}" }
impl Show<String> { show(s) => s }
impl alt() for Show<Int> { show(n) => "override" }

type Event = | Count(Int) | Message(String)
type Other = | End(String) | Start(Int)

fn display<T>(value:T) -> String {
    match value {
        [k](payload) => {
            let text = Show.show(payload)
            "{k}({text})"
        }
    }
}
fn render<T>(value:T) -> String { Show.show(value) }
fn apply(f, x) { f(x) }
fn explicit<A,B,R>(f: fn(A) -> B requires R, x:A) -> B requires R { f(x) }
fn pair<A,B>(a:A,b:B) { (display(a),display(b)) }
fn both(f,g,x,y) { (f(x),g(y)) }
fn all<T>(xs:List<T>) { xs |> List.map(display) }
"#;

#[test]
fn inferred_callback_rows_are_instantiated_at_each_call() {
    let text = format!(
        "{CALLBACK_ROWS}{}",
        r#"
fn ignore(f,x) { x }
fn via<T>(x:T) { apply(render,x) }
fn main() requires {} {
    (apply(render,1), explicit(render,"hi"), via(2) given alt(),
     both(render,render,3,"s"), ignore(render,4), List.map([5],render))
}
"#
    );
    assert_eq!(run(&text), r#"("1", "hi", "override", ("3", "s"), 4, ["5"])"#);
    rejected(&text.replace("apply(render,1)", "apply(render,true)"), "requires Show");
}

#[test]
fn independent_folds_keep_their_own_keys_and_argument_positions() {
    let text = format!(
        "{CALLBACK_ROWS}{}",
        r#"
fn flip<A,B>(a:A,b:B) { pair(b,a) }
fn main() requires {} {
    (flip(Count(1),End("a")), pair(Start(2),Message("b")) given alt(),
     pair(Count(3),Count(4)))
}
"#
    );
    assert_eq!(
        run(&text),
        r#"(("End(a)", "Count(1)"), ("Start(override)", "Message(b)"), ("Count(3)", "Count(4)"))"#
    );
    let p = load(&Source::new("fold.telos", text).expect("source")).expect("loaded");
    let sig = &p.report().signatures["flip"];
    assert_eq!(sig.member_rows.iter().map(|f| f.parameter).collect::<Vec<_>>(), [1, 0]);
    assert!(sig.member_rows.iter().all(|f| f.instances == ["Show<Payload>"]));
}

#[test]
fn callback_folds_wait_for_later_arguments_and_aliases() {
    let text = format!(
        "{CALLBACK_ROWS}{}",
        r#"
fn main() requires {} {
    let d = display
    (all([Count(1),Message("a")]) given alt(), List.map([Count(2)],d),
     apply(pair(Count(3),_),End("z")), List.map([Start(4)],fn(x){ display(x) }),
     explicit(display,Count(5)))
}
"#
    );
    assert_eq!(
        run(&text),
        r#"(["Count(override)", "Message(a)"], ["Count(2)"], ("Count(3)", "End(z)"), ["Start(4)"], "Count(5)")"#
    );
    rejected(&text.replace("Count(5)", "5"), "Expected a tagged union");
}

#[test]
fn callback_rows_do_not_bypass_an_inner_installation() {
    let text = format!(
        "{CALLBACK_ROWS}{}",
        r#"
fn installed(f,x) { f(x) given alt() }
fn main() { installed(render,1) }
"#
    );
    rejected(&text, "crosses a handler");
}

#[test]
fn packed_callbacks_keep_dispatch_and_per_answer_keys() {
    let text = format!(
        "{OPEN_REQUEST}{}",
        r#"
fn apply(f,x) { f(x) }
fn main() requires {} {
    (apply(execute, Effect<Store>.count) given custom(),
     apply(encode, Effect<Store>.reset)) given db()
}
"#
    );
    assert_eq!(run(&text), r#"("custom", "unit")"#);
    rejected(&text.replace(" given db()", ""), "requires Store");
}

#[test]
fn structural_prerequisites_follow_the_same_inferred_callback_rows() {
    let text = format!(
        "{CALLBACK_ROWS}{}",
        r#"
impl<k,T,R> Show<{ [k](T), ..R }> {
    show(value) => apply(display,value)
}
fn main() requires {} {
    (Show.show(Count(1)) given alt(), Show.show(End("ok")))
}
"#
    );
    assert_eq!(run(&text), r#"("Count(override)", "End(ok)")"#);
}

#[test]
fn nested_member_keys_depend_on_both_families() {
    let text = r#"
effect Combine<X,Y> = | combine(x:X,y:Y) -> String
type Left = | L(Int) | More(String)
type Right = | R(Bool)
impl Combine<Int,Bool> { combine(x,y) => "i" }
impl Combine<String,Bool> { combine(x,y) => "s" }
fn cross<A,B>(a:A,b:B) -> String {
    match a { [i](x) => match b { [j](y) => Combine.combine(x,y) } }
}
fn main() requires {} { (cross(L(3),R(true)),cross(More("x"),R(false))) }
"#;
    assert_eq!(run(text), r#"("i", "s")"#);
    rejected(
        &text.replace("impl Combine<String,Bool> { combine(x,y) => \"s\" }", ""),
        "requires Combine",
    );
}

#[test]
fn fixing_different_axes_to_the_same_family_keeps_both_templates() {
    let text = format!(
        "{CALLBACK_ROWS}{}",
        r#"
fn mixed<T>(x:T) { (pair(x,Count(1)),pair(Count(2),x)) }
fn main() requires {} { mixed(End("x")) }
"#
    );
    assert_eq!(run(&text), r#"(("End(x)", "Count(1)"), ("Count(2)", "End(x)"))"#);
}

#[test]
fn sibling_canonical_prerequisites_keep_their_own_instances() {
    let text = r#"
effect Render<T> = | render(value: T) -> String
effect Part<T> = | part(value: T) -> String

impl Part<Int> { part(n) => "number" }
impl Part<String> { part(s) => "text" }
impl Render<Int> requires p: Part<Int> { render(n) => p.part(n) }
impl Render<(Int, String)> requires { left: Render<Int>, right: Part<String> } {
    render(pair) => match pair {
        (x, y) => {
            let a = left.render(x)
            let b = right.part(y)
            "{a} {b}"
        }
    }
}

fn main() requires {} { Render.render((1, "s")) }
"#;
    assert_eq!(run(text), r#""number text""#);
}

#[test]
fn recursive_evidence_is_guarded_by_a_constructor_payload() {
    let text = r#"
type Count = | More(Count) | Stop
effect Size<T> = | size(value: T) -> Int
impl Size<Unit> { size(x) => 0 }
impl Size<Never> { size(x) => 0 }
impl<k, T, R> Size<{ [k](T), ..R } as U> requires { child: Size<T>, rest: Size<R> } {
    size(value) => match value {
        [k](x) => 1 + child.size(x)
        ..other => rest.size(other)
    }
}
fn main() requires {} { Size.size(More(More(Stop))) }
"#;
    assert_eq!(run(text), "3");
    // A request for the full input must still fail, even where the
    // constructor payload happens to have exactly the same type.
    rejected(
        &text
            .replace("child: Size<T>", "child: Size<U>")
            .replace("child.size(x)", "child.size(value)"),
        "does not terminate",
    );
}

#[test]
fn lists_in_constructor_payloads_instantiate_independently() {
    let text = r#"
type Tree<T> = | Leaf(T) | Node(List<Tree<T>>)
fn main() { (Node([Leaf(1)]), Node([Leaf("s")])) }
"#;
    assert_eq!(run(text), r#"(Node([Leaf(1)]), Node([Leaf("s")]))"#);
}

#[test]
fn generic_diamond_compares_substitutions_without_source_positions() {
    let text = r#"
effect Reader<T> = | read(key: T) -> T
effect Left = | ..Reader<List<Int>>
effect Right = | ..Reader<List<Int>>
effect Store = | ..Left | ..Right
impl store() for Store { read(key) => key }
fn main() requires {} { Store.read([1]) given store() }
"#;
    assert_eq!(run(text), "[1]");
    rejected(
        &text.replace("Right = | ..Reader<List<Int>>", "Right = | ..Reader<List<String>>"),
        "two operations named read",
    );
    rejected(
        &text.replace(
            "Right = | ..Reader<List<Int>>",
            "Right = | read(key: List<Int>) -> List<Int>",
        ),
        "two operations named read",
    );
}

#[test]
fn empty_interface_follows_the_declared_kind_without_row_patterns() {
    let source = r#"
effect Catalog<F> = | inspect(x: Effect<F>) -> String
impl Catalog<{}> { inspect(x) => "empty" }
fn main() requires {} { 1 }
"#;
    assert_eq!(run(source), "1");
    rejected(&source.replace("Catalog<{}>", "Catalog<effect {}>"), "syntax");
    rejected(&source.replace("Catalog<{}>", "Catalog<{ x: Int }>"), "Expected an effect");
}

#[test]
fn qualified_operations_pin_the_key_across_calls_and_callbacks() {
    let source = r#"
effect Show<T> = | show(x: T) -> String
impl Show<Int> { show(x) => "number" }
impl strings() for Show<String> { show(x) => x }
fn render<T>(x: T) requires Show<T> { Show<T>.show(x) }
fn both() requires Show<String> {
    (render("text"), Show<Int>.show(1), List.map([1, 2], Show<Int>.show))
}
fn main() requires {} { both() given strings() }
"#;
    assert_eq!(run(source), r#"("text", "number", ["number", "number"])"#);
    rejected(&source.replace("Show<Int>.show(1)", "Show<Int>.show(\"x\")"), "expected Int");
    rejected(&source.replace("Show<Int>.show(1)", "Show<Int>.missing(1)"), "no operation missing");
    rejected(
        &source.replace("Show<Int>.show(1)", "Show<Int, Int>.show(1)"),
        "takes 1 type argument",
    );
}

#[test]
fn qualified_execution_requires_authority_but_construction_is_pure() {
    let source = r#"
effect Fetch<T> = | get(id: Int) -> T
fn main() requires {} { Fetch<String>.get(1) }
"#;
    rejected(source, "requires Fetch");
    let pure = source.replace("Fetch<String>.get", "Effect<Fetch<String>>.get");
    load(&Source::new("request.telos", &pure).expect("source")).expect("pure constructor");
}

const CALLABLE_KEY: &str = r#"
effect Read<T> = | get -> T
impl numbers() for Read<Int> { get => 17 }
impl words() for Read<String> { get => "word" }
type Wrapped<F> = | Wrap(F)
effect Apply<S -> A, B> = | apply(source: S, arg: A) -> B
impl<A, B, R> Apply<Wrapped<fn(A) -> B requires R>, A, B> requires R {
    apply(Wrap(f), arg) => f(arg)
}
"#;

#[test]
fn callable_key_determines_the_input_output_and_requirement_row() {
    let program = format!(
        "{CALLABLE_KEY}{}",
        r#"
fn main() requires {} {
    let saved = Wrap(fn(n: Int) { n + Read<Int>.get })
    let label = Wrap(fn(n: Int) { (Read<String>.get, n) })
    (Apply.apply(saved, 3), Apply.apply(label, 4), Apply.apply(Wrap(fn(x: Bool) { x }), true)) given {
        words(), numbers()
    }
}
"#
    );
    assert_eq!(run(&program), r#"(20, ("word", 4), true)"#);
}

#[test]
fn mismatched_callback_evidence_cannot_discharge_a_callable_key() {
    let program = format!(
        "{CALLABLE_KEY}{}",
        r#"
fn main() requires {} {
    let saved = Wrap(fn(n: Int) { n + Read<Int>.get })
    Apply.apply(saved, 3) given words()
}
"#
    );
    rejected(&program, "requires Read");
}

#[test]
fn a_forwarded_row_must_be_determined_by_the_canonical_key() {
    rejected(
        r#"
effect Run<T> = | run(item: T) -> Int
impl<R> Run<Int> requires { ..R } {
    run(item) => item
}
"#,
        "whole row of a callable",
    );
}
