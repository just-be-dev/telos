//! The Rust reference for the JSON host protocol of `crates/telos-wasm` (its README): one
//! `telos_wasm::Session` behind stdin and stdout. `blood/tools/fuzz_session.py` drives it.
//!
//! Each input line is `<op>\t<request JSON>`, answered by one line, the response JSON, flushed.
//! For `load_artifact` the request is `@<path of the artifact file>`. A line `reset` answers
//! `reset` and starts a fresh session.
use std::io::{BufRead, Write};

use telos_wasm::Session;

fn answer(session: &mut Session, line: &[u8]) -> String {
    let tab = line.iter().position(|b| *b == b'\t').expect("a line is <op>, a tab and a request");
    let (op, request) = (&line[..tab], &line[tab + 1..]);
    let op = std::str::from_utf8(op).expect("an operation's name is UTF-8");
    if op != "load_artifact" {
        return session.handle(op, request);
    }
    let path = request.strip_prefix(b"@").expect("load_artifact takes @PATH");
    let path = std::str::from_utf8(path).expect("the path is UTF-8");
    session.handle(op, &std::fs::read(path).expect("reads the artifact"))
}

fn serve() {
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    let (mut session, mut line) = (Session::new(), Vec::new());
    while input.read_until(b'\n', &mut line).expect("reads stdin") > 0 {
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        let response = if line == b"reset" {
            session = Session::new();
            "reset".to_owned()
        } else {
            answer(&mut session, &line)
        };
        writeln!(out, "{response}").and_then(|()| out.flush()).expect("writes");
        line.clear();
    }
}

fn main() {
    // The parser and the checker recurse; the 8 MB of a main thread are not what is compared.
    let server = std::thread::Builder::new().stack_size(1 << 28).spawn(serve).expect("a thread");
    if server.join().is_err() {
        std::process::exit(101);
    }
}
