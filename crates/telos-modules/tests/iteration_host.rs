//! Host checks of the iteration design's acceptance plan (§H) that a portable corpus
//! case cannot express: cancelling a traversal while `Next` or the body waits at the
//! host, cleanup of a scope around a loop on every exit, and determinism of the
//! request trace (spec §2.2, §2.4, §7.1, §10).
use telos::{Execution, HostValue, Program, State};
use telos_modules::{MemoryHost, load_graph};

const SOURCE: &str = r#"
import std/iterate.{take}
import std/list.{collect}

effect Mail =
    | Receive(box: String) -> String?

effect Log =
    | Ev(label: String) -> Unit

error Bad(message: String)

type Inbox = | Inbox(String)

// Every item is a host request, made from where the loop runs.
impl Iterate<Inbox, String, Unit> requires Mail {
    Start(_) => ()
    Next(Inbox(box), _) => match Mail.Receive(box) {
        Some(message) => (message, ())
        None => None
    }
}

fn logged(body) {
    bracket(fn() { Log.Ev("open") }, fn(_) { Log.Ev("close") }, body)
}

fn check(message: String) -> Result<Int, Bad> {
    if message == "bad" { Err(Bad(message)) } else { Ok(1) }
}

// The body logs each item: the body waits at the host between two Next requests.
fn drain(box: String) -> Int requires { Mail, Log } {
    logged(fn(_) {
        mut n = 0
        for message in Inbox(box) {
            Log.Ev(message)
            n += 1
        }
        n
    })
}

fn until_stop(box: String) -> Int requires { Mail, Log } {
    logged(fn(_) {
        mut n = 0
        for message in Inbox(box) {
            if message == "stop" { break }
            n += 1
        }
        n
    })
}

fn first_long(box: String) -> String? requires { Mail, Log } {
    logged(fn(_) {
        for message in Inbox(box) {
            if message != "a" { return Some(message) }
        }
        None
    })
}

fn all_good(box: String) -> Result<Int, Bad> requires { Mail, Log } {
    logged(fn(_) {
        mut n = 0
        for message in Inbox(box) {
            n += check(message)!
        }
        Ok(n)
    })
}

// A view over the host source: cancelled while the view's source waits.
fn first_two(box: String) -> List<String> requires { Mail, Log } {
    logged(fn(_) { collect(take(Inbox(box), 2)) })
}
"#;

/// Link `SOURCE` as module `main` with the bundled `std/iterate`, then check it.
fn program() -> Program {
    let mut host = MemoryHost::new().with("main", SOURCE);
    let mut linked = load_graph(&mut host, "main").unwrap_or_else(|r| {
        panic!("{:?}", r.diagnostics.iter().map(|d| r.sources.render(d)).collect::<Vec<_>>())
    });
    let source = linked.sources.iter().next().expect("the entry").1.clone();
    let parsed =
        std::mem::replace(&mut linked.program, telos_syntax::ast::Program { decls: Vec::new() });
    Program::from_parsed(&source, parsed).unwrap_or_else(|e| {
        panic!("{}", e.diagnostic().map_or_else(|| format!("{e:?}"), |d| linked.render(d)))
    })
}

/// What a host does at a request: answer it, or cancel there.
enum Act {
    Answer(HostValue),
    Cancel,
}

/// Run `entry` on box "in", answering `Mail.Receive` from `mail` in order (then
/// `None`) and `Log.Ev` with unit, cancelling at the first request `cancel_at`
/// accepts. The request trace and the final state.
fn drive(entry: &str, mail: &[&str], cancel_at: impl Fn(&str) -> bool) -> (Vec<String>, State) {
    let p = program();
    let mut run: Execution =
        p.start(entry, &[HostValue::string("in")], &["Mail", "Log"]).expect("starts");
    let mut mail = mail.iter();
    let mut trace = Vec::new();
    let mut state = run.run().expect("runs");
    let mut cancelled = false;
    loop {
        let State::Suspended(s) = &state else { return (trace, state) };
        let args: Vec<String> = s.request.args.iter().map(ToString::to_string).collect();
        let line = format!("{}.{}({})", s.request.effect, s.request.op, args.join(", "));
        trace.push(line.clone());
        let act = if !cancelled && cancel_at(&line) {
            cancelled = true;
            Act::Cancel
        } else if s.request.op == "Receive" {
            Act::Answer(
                mail.next()
                    .map_or_else(HostValue::none, |m| HostValue::some(HostValue::string(*m))),
            )
        } else {
            Act::Answer(HostValue::Unit)
        };
        state = match act {
            Act::Cancel => {
                trace.push("cancel".to_owned());
                run.cancel(s.token).expect("cancels")
            }
            Act::Answer(v) => run.resume(s.token, &v).expect("resumes"),
        };
    }
}

fn never(_: &str) -> bool {
    false
}

const RECEIVE: &str = r#"Mail.Receive("in")"#;

#[test]
fn a_completed_traversal_releases_once_after_the_last_next() {
    let (trace, state) = drive("drain", &["x", "y"], never);
    assert_eq!(
        trace,
        [
            r#"Log.Ev("open")"#,
            RECEIVE,
            r#"Log.Ev("x")"#,
            RECEIVE,
            r#"Log.Ev("y")"#,
            RECEIVE,
            r#"Log.Ev("close")"#,
        ]
    );
    assert_eq!(state, State::Done(HostValue::int(2)));
}

#[test]
fn cancelling_while_next_waits_requests_nothing_more_and_releases_once() {
    // The second Receive is pending at the host when the host cancels.
    let seen = std::cell::Cell::new(0);
    let (trace, state) = drive("drain", &["x", "y"], |line| {
        if line == RECEIVE {
            seen.set(seen.get() + 1);
        }
        line == RECEIVE && seen.get() == 2
    });
    assert_eq!(
        trace,
        [r#"Log.Ev("open")"#, RECEIVE, r#"Log.Ev("x")"#, RECEIVE, "cancel", r#"Log.Ev("close")"#]
    );
    assert_eq!(state, State::Cancelled);
}

#[test]
fn cancelling_while_the_body_waits_requests_no_next() {
    let (trace, state) = drive("drain", &["x", "y"], |line| line == r#"Log.Ev("x")"#);
    assert_eq!(
        trace,
        [r#"Log.Ev("open")"#, RECEIVE, r#"Log.Ev("x")"#, "cancel", r#"Log.Ev("close")"#]
    );
    assert_eq!(state, State::Cancelled);
}

#[test]
fn cancelling_inside_a_view_stops_its_source() {
    let (trace, state) = drive("first_two", &["x", "y"], |line| line == RECEIVE);
    assert_eq!(trace, [r#"Log.Ev("open")"#, RECEIVE, "cancel", r#"Log.Ev("close")"#]);
    assert_eq!(state, State::Cancelled);
    // Uncancelled, take asks for exactly two items.
    let (trace, state) = drive("first_two", &["x", "y", "z"], never);
    assert_eq!(trace, [r#"Log.Ev("open")"#, RECEIVE, RECEIVE, r#"Log.Ev("close")"#]);
    assert_eq!(
        state,
        State::Done(HostValue::List(vec![HostValue::string("x"), HostValue::string("y")]))
    );
}

#[test]
fn break_return_and_failure_release_once_after_the_last_next() {
    let close = r#"Log.Ev("close")"#;
    let open = r#"Log.Ev("open")"#;
    let (trace, state) = drive("until_stop", &["x", "stop", "never"], never);
    assert_eq!(trace, [open, RECEIVE, RECEIVE, close]);
    assert_eq!(state, State::Done(HostValue::int(1)));

    let (trace, state) = drive("first_long", &["a", "bb", "never"], never);
    assert_eq!(trace, [open, RECEIVE, RECEIVE, close]);
    assert_eq!(state, State::Done(HostValue::some(HostValue::string("bb"))));

    let (trace, state) = drive("all_good", &["x", "bad", "never"], never);
    assert_eq!(trace, [open, RECEIVE, RECEIVE, close]);
    let bad = HostValue::err(HostValue::error("Bad", vec![HostValue::string("bad")]));
    assert_eq!(state, State::Done(bad));
}

#[test]
fn two_runs_give_one_trace() {
    for entry in ["drain", "until_stop", "first_long", "all_good", "first_two"] {
        let mail = ["a", "bb", "stop", "bad"];
        assert_eq!(drive(entry, &mail, never), drive(entry, &mail, never), "{entry}");
    }
}
