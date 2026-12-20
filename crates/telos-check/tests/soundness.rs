//! Regressions for three soundness holes: programs the checker verified that then
//! failed at run time with a type error (F1 inferred error sets closed by a match,
//! F2 generic effect requests, F3 comparability of union and error payloads), and the
//! valid programs next to them that must stay accepted.

use telos_check::{CheckReport, Status, check};
use telos_core::Source;

fn report(text: &str) -> (Source, CheckReport) {
    let s = Source::new("test.telos", text).expect("small");
    let program = telos_syntax::parse(&s).expect("parses");
    let r = check(&program);
    (s, r)
}

/// `severity[code]@line` for each diagnostic.
fn found(s: &Source, r: &CheckReport) -> Vec<String> {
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
fn verified(text: &str) {
    let (s, r) = report(text);
    let rendered: Vec<String> = r.diagnostics.iter().map(|d| d.render(&s)).collect();
    assert_eq!(r.status, Status::Verified, "{}", rendered.join("\n"));
}

#[track_caller]
fn rejects(text: &str, expected: &[&str]) {
    let (s, r) = report(text);
    assert_eq!(r.status, Status::Rejected, "{text}");
    assert_eq!(found(&s, &r), expected, "{text}");
}

#[track_caller]
fn status(text: &str, expected: Status) {
    let (s, r) = report(text);
    let rendered: Vec<String> = r.diagnostics.iter().map(|d| d.render(&s)).collect();
    assert_eq!(r.status, expected, "{}", rendered.join("\n"));
}

#[test]
fn f1_match_closes_inferred_error_set_at_callers() {
    rejects(
        r#"
error A
error B
fn h(r) {
    match r {
        Ok(n) => n
        Err(A) => 1
    }
}
fn g(n: Int) -> Result<Int, B> { Err(B) }
fn main() -> Int { h(g(0)) }
"#,
        &["error[undeclared-error]@11"],
    );
}

#[test]
fn f1_closed_row_still_takes_its_written_errors() {
    verified(
        r#"
error A
error B
fn h(r) {
    match r {
        Ok(n) => n
        Err(A) => 1
    }
}
fn g(n: Int) -> Result<Int, A> { Err(A) }
fn main() -> Int { h(g(0)) + h(Ok(2)) }
"#,
    );
}

#[test]
fn f1_error_catch_all_keeps_the_row_open() {
    verified(
        r#"
error A
error B
fn h(r) {
    match r {
        Ok(n) => n
        Err(A) => 1
        Err(_) => 2
    }
}
fn g(n: Int) -> Result<Int, B> { Err(B) }
fn main() -> Int { h(g(0)) }
"#,
    );
}

#[test]
fn f1_wildcard_keeps_the_row_open() {
    verified(
        r#"
error A
error B
fn h(r) {
    match r {
        Err(A) => 1
        _ => 2
    }
}
fn g(n: Int) -> Result<Int, A | B> { Err(B) }
fn main() -> Int { h(g(0)) }
"#,
    );
}

#[test]
fn f1_row_joined_with_a_known_error_is_closed() {
    rejects(
        r#"
error A
error B
fn h(r, c: Bool) {
    let s = if c { r } else { Err(A) }
    match s {
        Ok(n) => n
        Err(A) => 1
    }
}
fn g(n: Int) -> Result<Int, B> { Err(B) }
fn main() -> Int { h(g(0), true) }
"#,
        &["error[undeclared-error]@12"],
    );
}

#[test]
fn f1_recursive_function_closes_its_row() {
    verified(
        r#"
error A
error B
fn h(r, n: Int) -> Int {
    if n == 0 {
        match r {
            Ok(v) => v
            Err(A) => 1
        }
    } else {
        h(r, n - 1)
    }
}
fn main() -> Int { h(Err(A), 3) + h(Ok(1), 2) }
"#,
    );
}

#[test]
fn f1_recursive_function_rejects_an_unlisted_error() {
    rejects(
        r#"
error A
error B
fn h(r, n: Int) -> Int {
    if n == 0 {
        match r {
            Ok(v) => v
            Err(A) => 1
        }
    } else {
        h(r, n - 1)
    }
}
fn main() -> Int { h(Err(B), 3) }
"#,
        &["error[undeclared-error]@14"],
    );
}

#[test]
fn f1_closed_row_is_generic_over_its_members() {
    verified(
        r#"
error A
error B
fn h(r) {
    match r {
        Ok(n) => n
        Err(A) => 1
        Err(B) => 2
    }
}
fn ga(n: Int) -> Result<Int, A> { Err(A) }
fn gb(n: Int) -> Result<Int, B> { Err(B) }
fn main() -> Int { h(ga(0)) + h(gb(0)) }
"#,
    );
}

#[test]
fn f1_declared_error_set_unchanged() {
    verified(
        r#"
error A
error B
fn h(r: Result<Int, A | B>) -> Int {
    match r {
        Ok(n) => n
        Err(A) => 1
        Err(B) => 2
    }
}
fn main() -> Int { h(Err(B)) }
"#,
    );
}

#[test]
fn f2_generic_effect_labels_cover_every_operation() {
    verified(
        r#"
effect Src<T> = | count -> Int | get -> T
fn name<T>(e: Effect<Src<T>, Int>) -> String requires {} {
    match e {
        Src.count => "count"
        Src.get => "get"
    }
}
fn main() -> String { name(Effect<Src<Int>>.get) }
"#,
    );
}

#[test]
fn f2_matched_operation_refines_the_answer_parameter() {
    verified(
        r#"
effect Src<T> = | count -> Int | get -> T
fn answer<T>(e: Effect<Src<T>, Int>, t: T) -> Int requires {} {
    match e {
        Src.count => 1
        Src.get => t + 41
    }
}
fn main() -> Int { answer(Effect<Src<Int>>.get, 1) }
"#,
    );
}

#[test]
fn f2_refinement_stays_in_its_arm() {
    status(
        r#"
effect Src<T> = | count -> Int | get -> T
fn answer<T>(e: Effect<Src<T>, Int>, t: T) -> Int requires {} {
    match e {
        Src.count => t + 1
        Src.get => 0
    }
}
fn main() -> Int { 0 }
"#,
        Status::Rejected,
    );
}

#[test]
fn f2_label_binder_over_a_concrete_instance() {
    verified(
        r#"
effect Src<T> = | count -> Int | get -> T
fn name(e: Effect<Src<String>, Int>) -> String requires {} {
    match e { [k] => k }
}
fn main() -> String { name(Effect<Src<String>>.count) }
"#,
    );
}

#[test]
fn f2_impossible_operation_arm_is_still_rejected() {
    status(
        r#"
effect Src<T> = | count -> Int | get -> T
fn name(e: Effect<Src<String>, Int>) -> String requires {} {
    match e {
        Src.count => "count"
        Src.get => "get"
    }
}
fn main() -> String { name(Effect<Src<String>>.count) }
"#,
        Status::Rejected,
    );
}

#[test]
fn f2_label_binder_over_structural_answers() {
    verified(
        r#"
effect Src<T> = | count -> Int | all -> List<T>
fn name<T>(e: Effect<Src<T>, Int>) -> String requires {} {
    match e { [k] => k }
}
fn main() -> String { name(Effect<Src<String>>.count) }
"#,
    );
}

#[test]
fn f2_label_binder_with_payloads() {
    verified(
        r#"
effect Kv<T> = | put(key: String, value: T) -> Int | read(key: String) -> T
fn label<T>(e: Effect<Kv<T>, Int>) -> String requires {} {
    match e { [k] => k }
}
fn main() -> String {
    let a = label(Effect<Kv<Int>>.read("x"))
    let b = label(Effect<Kv<Int>>.put("x", 3))
    "${a} ${b}"
}
"#,
    );
}

#[test]
fn f3_function_in_union_payload() {
    rejects(
        r#"
type T = | F(fn() -> Int) | N
fn main() -> Bool {
    let f = fn() { 1 }
    F(f) == F(f)
}
"#,
        &["error[not-comparable]@5"],
    );
}

#[test]
fn f3_function_in_error_payload() {
    rejects(
        r#"
error E(f: fn() -> Int)
fn main() -> Bool {
    let f = fn() { 1 }
    let a: Result<Int, E> = Err(E(f))
    a == a
}
"#,
        &["error[not-comparable]@6"],
    );
}

#[test]
fn f3_function_in_recursive_union() {
    rejects(
        r#"
type L = | Cons(fn() -> Int, L) | Nil
fn main() -> Bool {
    let f = fn() { 1 }
    Cons(f, Nil) == Cons(f, Nil)
}
"#,
        &["error[not-comparable]@5"],
    );
}

#[test]
fn f3_recursive_union_of_data_is_comparable() {
    verified(
        r#"
type L = | Cons(Int, L) | Nil
fn main() -> Bool { Cons(1, Cons(2, Nil)) == Cons(1, Cons(2, Nil)) }
"#,
    );
}

#[test]
fn f3_generic_union_of_data_is_comparable() {
    verified(
        r#"
type Tree<T> = | Leaf(T) | Node(Tree<T>, Tree<T>)
fn main() -> Bool { Node(Leaf(1), Leaf(2)) == Node(Leaf(1), Leaf(2)) }
"#,
    );
}

#[test]
fn f3_generic_union_instantiated_with_a_function() {
    rejects(
        r#"
type Tree<T> = | Leaf(T) | Node(Tree<T>, Tree<T>)
fn main() -> Bool {
    let f = fn() { 1 }
    Leaf(f) == Leaf(f)
}
"#,
        &["error[not-comparable]@5"],
    );
}

#[test]
fn f3_phantom_type_argument_is_not_compared() {
    verified(
        r#"
type Tag<T> = | Tag
fn main() -> Bool {
    let a: Tag<fn() -> Int> = Tag
    a == a
}
"#,
    );
}

#[test]
fn f3_error_of_data_is_comparable() {
    verified(
        r#"
error E(code: Int)
fn main() -> Bool {
    let a: Result<Int, E> = Err(E(1))
    a == Err(E(1))
}
"#,
    );
}

#[test]
fn f3_function_in_union_in_error_payload() {
    rejects(
        r#"
type W = | W(fn() -> Int)
error E(w: W)
fn main() -> Bool {
    let a: Result<Int, E> = Err(E(W(fn() { 1 })))
    a == a
}
"#,
        &["error[not-comparable]@6"],
    );
}

#[test]
fn f3_compared_inferred_error_set_refuses_a_function_payload() {
    rejects(
        r#"
error E(f: fn() -> Int)
error C(code: Int)
fn same(r) -> Bool {
    let n = match r {
        Ok(v) => v + 0
        _ => 0
    }
    r == r
}
fn main() -> Bool {
    let a: Result<Int, E> = Err(E(fn() { 1 }))
    same(a)
}
"#,
        &["error[not-comparable]@13"],
    );
}

#[test]
fn f3_compared_inferred_error_set_takes_data_payloads() {
    verified(
        r#"
error E(f: fn() -> Int)
error C(code: Int)
fn same(r) -> Bool {
    let n = match r {
        Ok(v) => v + 0
        _ => 0
    }
    r == r
}
fn main() -> Bool {
    let a: Result<Int, C> = Err(C(1))
    same(a)
}
"#,
    );
}

#[test]
fn f3_function_in_mutually_recursive_union() {
    rejects(
        r#"
type A = | A1(B) | A0
type B = | B1(A) | B2(fn() -> Int)
fn main() -> Bool { A0 == A0 }
"#,
        &["error[not-comparable]@4"],
    );
}

#[test]
fn f3_generic_union_compared_is_incomplete() {
    status(
        r#"
type Box<T> = | Box(T)
fn same<T>(x: Box<T>) -> Bool { x == x }
fn main() -> Bool { same(Box(fn() { 1 })) }
"#,
        Status::Incomplete,
    );
}

#[test]
fn f3_list_of_generic_compared_is_incomplete() {
    status(
        r#"
fn same(x) -> Bool { [x] == [x] }
fn main() -> Bool { same(fn() { 1 }) }
"#,
        Status::Incomplete,
    );
}

#[test]
fn f3_empty_list_comparison_is_verified() {
    verified(
        r#"
fn main() -> Bool { [] == [] }
"#,
    );
}

#[test]
fn f3_local_none_comparison_is_verified() {
    verified(
        r#"
fn main() -> Bool {
    let a = None
    a == None
}
"#,
    );
}

// Instances of one union, and error sets, told apart by identity: two variables or two
// inferred error sets that print alike are still different types.

#[test]
fn f3_second_instance_with_a_type_parameter_is_incomplete_in_either_order() {
    for compared in
        ["(N, B(y)) == (N, B(y))", "(B(y), N) == (B(y), N)", "{a: N, b: B(y)} == {a: N, b: B(y)}"]
    {
        status(
            &format!(
                "type Box<T> = | B(T) | N\nfn f(y) {{ {compared} }}\nfn main() -> Bool {{ f(fn(x: Int) {{ x }}) }}\n"
            ),
            Status::Incomplete,
        );
    }
}

#[test]
fn f3_two_compared_error_sets_are_both_marked_in_either_order() {
    for (compared, args) in [
        ("(B(r), B(s))", "Ok(1), Err(F(fn(x) { x }))"),
        ("(B(s), B(r))", "Err(F(fn(x) { x })), Ok(1)"),
    ] {
        let (s, r) = report(&format!(
            "error F(f: fn(Int) -> Int)\ntype Box<T> = | B(T)\nfn f(r, s) {{\n    let _ = [r, Ok(1)]\n    let _ = [s, Ok(1)]\n    {compared} == {compared}\n}}\nfn main() -> Bool {{ f({args}) }}\n"
        ));
        assert_eq!(r.status, Status::Rejected, "{compared}");
        assert_eq!(found(&s, &r), ["error[not-comparable]@8"], "{compared}");
    }
}

#[test]
fn f3_two_compared_error_sets_with_comparable_errors_are_verified() {
    verified(
        r"
error E(code: Int)
type Box<T> = | B(T)
fn f(r, s) {
    let _ = [r, Ok(1)]
    let _ = [s, Ok(1)]
    (B(r), B(s)) == (B(r), B(s))
}
fn main() -> Bool { f(Ok(1), Err(E(2))) }
",
    );
    verified("type Box<T> = | B(T) | N\nfn main() -> Bool { (N, B(1)) == (N, B(1)) }\n");
}

#[test]
fn f3_union_with_growing_arguments_ends() {
    verified(
        "type G<T> = | Leaf(T) | Deep(G<List<T>>)\nfn main() -> Bool { Leaf(1) == Leaf(1) }\n",
    );
    rejects(
        "type G<T> = | Leaf(T) | Deep(G<List<T>>) | K(fn(Int) -> Int)\nfn main() -> Bool { Leaf(1) == Leaf(1) }\n",
        &["error[not-comparable]@2"],
    );
    status(
        "type G<T> = | Leaf(T) | Deep(G<List<T>>)\nfn f(y) { Leaf(y) == Leaf(y) }\nfn main() -> Bool { f(fn(x: Int) { x }) }\n",
        Status::Incomplete,
    );
    rejects(
        r"
error F(f: fn(Int) -> Int)
type G<T> = | Leaf(T) | Deep(G<List<T>>)
fn f(r) {
    let _ = [r, Ok(1)]
    Leaf(r) == Leaf(r)
}
fn main() -> Bool { f(Err(F(fn(x) { x }))) }
",
        &["error[not-comparable]@8"],
    );
}
