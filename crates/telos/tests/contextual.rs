//! Contextual constructor lookup through checked loading and execution.
use telos::load;
use telos_core::Source;

fn run(text: &str) -> String {
    let source = Source::new("contextual.telos", text).expect("source");
    load(&source).expect("loads").call("main", &[]).expect("runs").to_string()
}

#[test]
fn contextual() {
    assert_eq!(
        run(r#"
type Weight = | Medium | Bold
type Size = | Small | Medium
type Action = | Resize(Size) | Reset
fn initial() -> Action { .Resize(.Medium) }
fn label(a: Action) -> Int {
    match a {
        .Resize(.Medium) => 42
        .Resize(.Small) => 0
        .Reset => 1
    }
}
fn style(s: { weight: Weight, size: Size }) -> Bool {
    s.weight == .Medium && .Medium == s.size
}
fn main() {
    mut size: Size = .Small
    size = .Medium
    (label(initial()), style({weight: .Medium, size: .Medium}), size == .Medium)
}
"#),
        "(42, true, true)"
    );
}

#[test]
fn constructors() {
    assert_eq!(
        run(r#"
type Event<T> = | Received(T) | Closed
fn events(xs: List<Int>) -> List<Event<Int>> { xs |> List.map(.Received) }
fn main() { events([1,2]) }
"#),
        "[Received(1), Received(2)]"
    );
}

#[test]
fn reject() {
    for body in [
        ".Ready",
        " .Ready == .Ready",
        "let s: State = .Missing\n s",
        "let s: State = .Ready(1)\n s",
    ] {
        let text = format!("type State = | Ready\nfn main() {{ {body} }}");
        assert!(load(&Source::new("bad", &text).expect("source")).is_err(), "{body}");
    }
}
#[test]
fn descriptions() {
    assert_eq!(
        run(r#"
effect Console = | Print(message: String) -> Unit
fn greeting() -> Effect<Console> { .Print("hello") }
fn main() { match greeting() { Console.Print(s) => s } }
"#),
        "\"hello\""
    );
}
#[test]
fn lists_and_options() {
    assert_eq!(
        run(r#"
type State = | Ready | Busy
fn states() -> List<State> { [.Ready, .Busy] }
fn pick(b: Bool) -> State { b ? .Ready ?? .Busy }
fn main() {
    let x: State? = .Some(.Ready)
    match x {
        .Some(state) => state == pick(true) && states() == [.Ready, .Busy]
        .None => false
    }
}
"#),
        "true"
    );
}
#[test]
fn composed() {
    assert_eq!(
        run(r#"
type Mouse = | Click(Int)
type Event = | ..Mouse | Quit
type Input = Event
fn read(e: Event) -> Int {
    match e {
        .Click(x) => x
        .Quit => 0
    }
}
fn main() {
    let item: Input = true ? .Click(42) ?? .Quit
    read(item)
}
"#),
        "42"
    );
}

#[test]
fn ambient_effect_is_not_a_constructor_context() {
    let source = Source::new(
        "bad.telos",
        "effect Log = | Write(n: Int) -> Unit\nfn main() -> Unit requires Log { .Write(1) }",
    )
    .expect("source");
    assert!(load(&source).is_err());
}

#[test]
fn explicit_return_and_result() {
    assert_eq!(
        run(r#"
error Missing
type State = | Ready
fn pick() -> Result<State, Missing> { return .Ok(.Ready) }
fn main() {
    match pick() {
        .Ok(.Ready) => 42
        .Err(_) => 0
    }
}
"#),
        "42"
    );
}
