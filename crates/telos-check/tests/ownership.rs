//! Capture, lifetime and one-shot checks (§6.3, §6.4.2, §7): what the ownership pass
//! accepts and where it rejects.

use telos_check::{CheckReport, Status, check};
use telos_core::Source;

fn report(text: &str) -> (Source, CheckReport) {
    let s = Source::new("test.telos", text).expect("small");
    let program = telos_syntax::parse(&s).expect("parses");
    let r = check(&program);
    (s, r)
}

/// `severity[code]@line` for each diagnostic.
#[track_caller]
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
fn verified(text: &str) {
    let (s, r) = report(text);
    let rendered: Vec<String> = r.diagnostics.iter().map(|d| d.render(&s)).collect();
    assert_eq!(r.status, Status::Verified, "{}", rendered.join("\n"));
}

#[track_caller]
fn rejects(text: &str, expected: &[&str]) {
    assert_eq!(found(text), expected, "{text}");
    assert_eq!(report(text).1.status, Status::Rejected);
}

#[test]
fn accepts_one_shot_resumes_snapshots_and_local_instances() {
    verified(
        r#"effect Counter =
    | Next -> Int

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

impl branchy(flag: Bool) for Counter {
    Next with resume => {
        if flag { resume(1) } else { resume(2) }
    }
}

impl alias_once() for Counter {
    Next with resume => {
        let k = resume
        k(3)
    }
}

impl closure_once() for Counter {
    Next with resume => {
        let go = fn() { resume(4) }
        go()
    }
}

impl discard() for Counter {
    Next with resume => 0
}

fn snapshot() -> fn() -> Int {
    mut count = 5
    let s = count
    fn() { s }
}

fn counter() {
    mut count = 0
    fn() { count = count + 1
    count }
}

fn project() -> Int {
    let n = Counter.Next with counting_from(1) as c
    n
}

fn local_closure() -> Int {
    mut count = 0
    let bump = fn() { count = count + 1 }
    bump()
    bump()
    count
}

"#,
    );
}

#[test]
fn accepts_single_use_contracts_projections_and_branches() {
    verified(
        r#"effect Counter =
    | Next -> Int

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

fn once(f) { f() }
fn retry(f) { f() + f() }
fn keep(f) { f }
fn call_plain(f: fn() -> Int) -> Int { f() }

impl via_once() for Counter {
    Next with resume => once(fn() { resume(1) })
}


fn plain_ok() -> Int {
    call_plain(fn() { c.Next }) with counting_from(1) as c
}

fn projected() -> Int {
    let r = { reader: fn() { 1 }, n: 2 }
    let k = { reader: fn() { c.Next }, n: c.Next }.n with counting_from(1) as c
    k + r.n
}

impl in_match() for Counter {
    Next with resume => {
        match 1 {
            1 => resume(1)
            _ => resume(2)
        }
    }
}

impl loop_once() for Counter {
    Next with resume => {
        loop {
            break resume(1)
        }
    }
}

"#,
    );
}

#[test]
fn rejects_reused_continuations_and_escaping_instances() {
    rejects(
        r#"effect Counter =
    | Next -> Int

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

impl after_branch(flag: Bool) for Counter {
    Next with resume => {
        let a = if flag { resume(1) } else { 0 }
        a + resume(2)
    }
}

impl alias_twice() for Counter {
    Next with resume => {
        let k = resume
        k(1) + resume(2)
    }
}

impl closure_twice() for Counter {
    Next with resume => {
        let go = fn() { resume(4) }
        go() + go()
    }
}

impl looped() for Counter {
    Next with resume => {
        mut total = 0
        for i in [1, 2] {
            total = total + resume(i)
        }
        total
    }
}

impl escapes() for Counter {
    Next with resume => {
        let f = fn() { resume(1) }
        0
    }
}

impl mapped() for Counter {
    Next with resume => {
        let xs = List.map([1, 2], fn(i) { resume(i) })
        0
    }
}

fn direct() {
    (fn() { c.Next }) with counting_from(1) as c
}

fn record() {
    { reader: fn() { c.Next }, n: 1 } with counting_from(1) as c
}

fn tuple() {
    (1, c) with counting_from(1) as c
}

fn ident<A>(x: A) -> A { x }

fn via_call() {
    ident(c) with counting_from(1) as c
}

fn outer_mut() -> Int {
    mut keep = fn() { 0 }
    let n = {
        keep = fn() { c.Next }
        1
    } with counting_from(1) as c
    n
}

fn returned_early() {
    {
        return c
    } with counting_from(1) as c
}

"#,
        &[
            "error[affine]@16",
            "error[affine]@23",
            "error[affine]@30",
            "error[affine]@38",
            "error[affine]@53",
            "error[capture]@59",
            "error[capture]@63",
            "error[capture]@67",
            "error[capture]@73",
            "error[capture]@79",
            "error[capture]@87",
        ],
    );
}

#[test]
fn rejects_through_parameter_summaries_and_control_flow() {
    rejects(
        r#"effect Counter =
    | Next -> Int

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

fn retry(f) { f() + f() }
fn keep(f) { f }

impl via_retry() for Counter {
    Next with resume => retry(fn() { resume(1) })
}

fn kept() {
    keep(fn() { c.Next }) with counting_from(1) as c
}

fn match_branch(flag: Bool) {
    match flag {
        true => fn() { c.Next }
        false => fn() { 0 }
    } with counting_from(1) as c
}

fn loop_break() {
    loop {
        break fn() { c.Next }
    } with counting_from(1) as c
}

"#,
        &["error[affine]@17", "error[capture]@21", "error[capture]@28", "error[capture]@34"],
    );
}

#[test]
fn rejects_instances_kept_by_callees_operations_and_cells() {
    rejects(
        r#"effect Counter =
    | Next -> Int

effect Registry =
    | Add(f: fn() -> Int) -> Unit

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

impl ignoring() for Registry {
    Add(f) => ()
}

fn register(f: fn() -> Int) requires Registry { Registry.Add(f) }

fn via_register() requires Registry {
    register(fn() { c.Next }) with counting_from(1) as c
}

fn direct_op() requires Registry {
    Registry.Add(fn() { c.Next }) with counting_from(1) as c
}

fn local_handler() -> Int {
    (Registry.Add(fn() { c.Next }) with ignoring()) with counting_from(1) as c
    0
}

fn setter() -> Int {
    mut saved = fn() { 0 }
    let set = fn(f: fn() -> Int) { saved = f }
    set(fn() { c.Next }) with counting_from(1) as c
    0
}

"#,
        &["error[capture]@23", "error[capture]@27", "error[capture]@38"],
    );
}

const STORAGE: &str = r#"effect Storage =
    | Read(key: String) -> String?
    | Write(key: String, value: String) -> Unit

impl memory_storage(tag: String) for Storage {
    Read(key) => Some(tag)
    Write(key, value) => ()
}
"#;

/// §6.1.3: a bound operation retains its receiver, but invoking it answers like a
/// request, so the answer may leave the installation (`compare_views`).
#[test]
fn a_bound_operations_answer_leaves_its_installation() {
    verified(&format!(
        r#"{STORAGE}
fn read_default() {{
    Storage.Read
}}

fn compare_views() {{
    {{
        let bound = store.Read
        let current = read_default()
        (bound("name"), current("name")) with memory_storage("other") as other
    }} with memory_storage("store") as store
}}

fn completed() {{
    {{ store.Read(_)("name") }} with memory_storage("store") as store
}}
"#
    ));
}

/// §3.1, §6.3: a partial application of an operation through a scoped instance is a
/// closure over the instance; it cannot leave the installation (it used to be taken
/// for a request with an owned answer, and failed only when called).
#[test]
fn rejects_a_partial_operation_escaping_its_installation() {
    rejects(
        &format!(
            r#"{STORAGE}
fn leak_partial() {{
    {{ store.Read(_) }} with memory_storage("store") as store
}}

fn leak_bound() {{
    {{ store.Write }} with memory_storage("store") as store
}}

fn leak_argument_partial(k: String) {{
    {{ store.Write(_, k) }} with memory_storage("store") as store
}}
"#
        ),
        &["error[capture]@11", "error[capture]@15", "error[capture]@19"],
    );
}

#[test]
fn a_joined_result_carries_what_the_child_returned() {
    // §9 rule 3: joining gives the child's result, so a child returning a sibling's
    // handle or the scope itself must not let it leave `Task.scope` through `Join`.
    rejects(
        "fn leak() -> Int {
    let h = Task.scope(fn(tasks) {
        let a = tasks.Fork(fn() { 1 })
        let b = tasks.Fork(fn() { a })
        b.Join
    })!
    h.Join
}",
        &["error[capture]@2"],
    );
    rejects(
        "fn leak() -> Int {
    let s = Task.scope(fn(tasks) {
        let c = tasks.Fork(fn() { tasks })
        c.Join
    })!
    0
}",
        &["error[capture]@2"],
    );
    verified(
        "fn inside() -> Int {
    Task.scope(fn(tasks) {
        let a = tasks.Fork(fn() { 1 })
        let b = tasks.Fork(fn() { a })
        b.Join.Join
    })!
}
fn data() -> (Int, String) {
    Task.scope(fn(tasks) { tasks.Fork(fn() { (1, \"x\") }).Join })!
}",
    );
}
