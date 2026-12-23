//! The Rust side of blood/journal/drive.blood: durable runs behind the line protocol described
//! there, for blood/tools/parity_journal.py.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::{BufRead, Write as _};
use std::rc::Rc;

use telos::{CallError, HostValue};
use telos_core::Source;
use telos_journal::codec::{decode_value, encode_value};
use telos_journal::{
    Binding, Correlation, Delivery, DurableProgram, DurableRun, FileStore, JournalError,
    OperationClass, Outcome, PendingOperation, RunId, Status, Store, StoreError,
};

#[derive(Default)]
struct Journal {
    records: Vec<Vec<u8>>,
    /// Appends until one fails (1: the next one); 0 for none.
    fail_in: u64,
    /// The failing append is committed all the same.
    kept: bool,
    /// Keeps the records instead.
    file: Option<FileStore>,
}

#[derive(Clone, Default)]
struct DriveStore(Rc<RefCell<Journal>>);

impl Store for DriveStore {
    fn records(&mut self) -> Result<Vec<Vec<u8>>, StoreError> {
        let mut j = self.0.borrow_mut();
        match &mut j.file {
            Some(file) => file.records(),
            None => Ok(j.records.clone()),
        }
    }

    fn append(&mut self, index: u64, record: &[u8]) -> Result<(), StoreError> {
        let mut j = self.0.borrow_mut();
        if let Some(file) = &mut j.file {
            return file.append(index, record);
        }
        let found = j.records.len() as u64;
        if index != found {
            return Err(StoreError::Conflict { expected: index, found });
        }
        let fails = j.fail_in == 1;
        j.fail_in = j.fail_in.saturating_sub(1);
        if !fails || j.kept {
            j.records.push(record.to_vec());
        }
        if fails { Err(StoreError::Io("the disk is full".to_owned())) } else { Ok(()) }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn value(s: &str) -> HostValue {
    // `opaque` stands for a value with no encoding.
    if s == "opaque" { HostValue::Opaque("<fn f>".to_owned()) } else { decode_value(&unhex(s)).unwrap() }
}

fn show(v: &HostValue) -> String {
    encode_value(v).map_or_else(|_| "opaque".to_owned(), |b| hex(&b))
}

fn message(e: &CallError) -> &str {
    match e {
        CallError::Host(d) | CallError::Failed(d) | CallError::Unsupported(d) => &d.message,
    }
}

/// `text` with the `{e:?}` of a call error in it cut down to the error's message.
fn plain(text: &str) -> String {
    for head in ["a request whose answer type refuses it (", "a batch the runtime refuses ("] {
        if text.starts_with(head)
            && let Some(i) = text.find("message: \"")
        {
            let literal = &text[i + 9..];
            let mut end = 1;
            while !literal[end..].starts_with('"') {
                end += if literal[end..].starts_with('\\') { 2 } else { literal[end..].chars().next().unwrap().len_utf8() };
            }
            let text: String = unescape(&literal[1..end]);
            return format!("{head}{text})");
        }
    }
    text.to_owned()
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('u') => {
                let code: String = chars.by_ref().skip(1).take_while(|&c| c != '}').collect();
                out.push(char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap());
            }
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

fn error(e: &JournalError) -> String {
    let (kind, text) = match e {
        JournalError::Store(_) => ("store", e.to_string()),
        JournalError::Codec(_) => ("codec", e.to_string()),
        JournalError::Start(c) => ("start", format!("cannot start: {}", message(c))),
        JournalError::Version { .. } => ("version", e.to_string()),
        JournalError::Divergence { record, recorded, replayed } => (
            "divergence",
            JournalError::Divergence {
                record: *record,
                recorded: recorded.clone(),
                replayed: plain(replayed),
            }
            .to_string(),
        ),
        JournalError::NotDurable(_) => ("not-durable", e.to_string()),
        JournalError::Stale(_) => ("stale", e.to_string()),
        JournalError::Refused(c) => ("refused", format!("answer refused: {}", message(c))),
        JournalError::Journal(_) => ("journal", e.to_string()),
        JournalError::Poisoned => ("poisoned", e.to_string()),
    };
    format!("error {kind} {}", line(&text))
}

/// `text` on one line.
fn line(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n")
}

fn pending(p: &PendingOperation) -> String {
    let class = match p.binding.class {
        OperationClass::Observation => 'o',
        OperationClass::Command => 'c',
        OperationClass::Wait => 'w',
    };
    let delivery = match p.delivery {
        Delivery::NotStarted => 0,
        Delivery::MaybeDelivered(n) => n,
    };
    let args: Vec<String> = p.args.iter().map(show).collect();
    format!(
        "{} {} {} {} {class} {delivery} {} [{}]",
        p.correlation, p.effect, p.operation, p.binding.version, p.recovered, args.join(" ")
    )
}

#[derive(Default)]
struct Session {
    path: String,
    program: Option<DurableProgram>,
    bindings: Vec<Binding>,
    store: DriveStore,
    run: Option<DurableRun<DriveStore>>,
    /// How many records were printed.
    shown: usize,
}

impl Session {
    fn load(&mut self) -> Result<DurableProgram, String> {
        let text = std::fs::read_to_string(&self.path).map_err(|e| e.to_string())?;
        let source = Source::new("t.telos", text).map_err(|_| "too large".to_owned())?;
        DurableProgram::load(&source).map_err(|_| "refused".to_owned())
    }

    fn opened(&mut self, r: Result<(DurableRun<DriveStore>, Status), JournalError>) -> String {
        match r {
            Ok((run, status)) => {
                assert_eq!(*run.status(), status);
                self.run = Some(run);
                "ok".to_owned()
            }
            Err(e) => {
                self.run = None;
                error(&e)
            }
        }
    }

    fn command(&mut self, words: &[&str]) -> String {
        match words {
            ["load", path] => {
                self.path = (*path).to_owned();
                self.run = None;
                return match self.load() {
                    Ok(p) => {
                        self.program = Some(p);
                        "ok".to_owned()
                    }
                    Err(e) => e,
                };
            }
            ["build", name] => {
                self.program = self.program.take().map(|p| p.with_implementation(name));
                return "ok".to_owned();
            }
            ["frames", n] => {
                let limits = telos::Limits { max_frames: n.parse().unwrap(), ..Default::default() };
                self.program = self.program.take().map(|p| p.with_limits(limits));
                return "ok".to_owned();
            }
            ["collect"] => {
                let collection = telos::Collection::EverySafePoint;
                let limits = telos::Limits { collection, ..Default::default() };
                self.program = self.program.take().map(|p| p.with_limits(limits));
                return "ok".to_owned();
            }
            ["bind", rest @ ..] => {
                self.bindings = rest
                    .chunks(3)
                    .map(|b| {
                        let class = match b[2] {
                            "o" => OperationClass::Observation,
                            "c" => OperationClass::Command,
                            _ => OperationClass::Wait,
                        };
                        Binding::new(b[0], b[1], class)
                    })
                    .collect();
                return "ok".to_owned();
            }
            ["journal", records @ ..] => {
                let records: Vec<_> = records.iter().map(|r| unhex(r)).collect();
                self.shown = records.len();
                self.store = DriveStore(Rc::new(RefCell::new(Journal { records, ..Journal::default() })));
                self.run = None;
                return "ok".to_owned();
            }
            ["fail", n, kept] => {
                let mut j = self.store.0.borrow_mut();
                j.fail_in = n.parse().unwrap();
                j.kept = *kept == "kept";
                return "ok".to_owned();
            }
            _ => {}
        }
        let Some(program) = self.program.clone() else { return "no program".to_owned() };
        let store = self.store.clone();
        match words {
            ["start", id, entry, args @ ..] => {
                let args: Vec<_> = args.iter().map(|a| value(a)).collect();
                let Some(id) = RunId::new(id) else { return "bad run".to_owned() };
                let r = DurableRun::start(&program, store, id, entry, &args, &self.bindings);
                return self.opened(r);
            }
            ["recover"] => {
                let r = DurableRun::recover(&program, store, &self.bindings);
                return self.opened(r);
            }
            ["verify"] => {
                let r = DurableRun::verify(&program, store, &self.bindings);
                return self.opened(r);
            }
            _ => {}
        }
        let Some(run) = self.run.as_mut() else { return "no run".to_owned() };
        let mut named = Vec::new();
        for c in words[1..].iter().step_by(2) {
            match c.parse::<Correlation>() {
                Ok(c) => named.push(c),
                Err(e) => return format!("bad correlation {e}"),
            }
        }
        let before = run.status().clone();
        let done = match words[0] {
            "dispatch" => return run.begin_dispatch(&named[0]).map_or_else(|e| error(&e), |n| format!("ok {n}")),
            "cancel" => run.cancel(&named[0]),
            "answer" => run.answer(&named[0], &value(words[2])),
            "together" => {
                let values = words[2..].iter().step_by(2).map(|v| value(v));
                run.answer_together(&named.into_iter().zip(values).collect::<Vec<_>>())
            }
            _ => return "bad command".to_owned(),
        };
        match done {
            Ok(status) => {
                assert_eq!(*run.status(), status);
                "ok".to_owned()
            }
            Err(e) => {
                assert_eq!(*run.status(), before);
                error(&e)
            }
        }
    }

    fn state(&mut self) -> String {
        let mut out = String::new();
        if let Some(run) = self.run.as_mut() {
            match run.status() {
                Status::Waiting(p) => writeln!(out, "waiting {}", p.correlation),
                Status::Finished(Outcome::Done(v)) => writeln!(out, "done {}", show(v)),
                Status::Finished(Outcome::Cancelled) => writeln!(out, "cancelled"),
                Status::Finished(Outcome::Failed { kind, code, message }) => {
                    writeln!(out, "failed {kind} {code} {}", line(message))
                }
            }
            .unwrap();
            for p in run.pending() {
                writeln!(out, "pending {}", pending(&p)).unwrap();
            }
            for p in run.take_withdrawn() {
                writeln!(out, "withdrawn {}", pending(&p)).unwrap();
            }
            writeln!(out, "committed {}", run.committed()).unwrap();
        }
        let records = self.store.records().unwrap();
        for r in &records[self.shown..] {
            writeln!(out, "+ {}", hex(r)).unwrap();
        }
        self.shown = records.len();
        out
    }
}

fn main() {
    let mut session = Session::default();
    if let Some(path) = std::env::args().nth(1) {
        session.store.0.borrow_mut().file = Some(FileStore::open(path).unwrap());
    }
    let mut out = std::io::stdout().lock();
    for input in std::io::stdin().lock().lines() {
        let input = input.unwrap();
        let words: Vec<&str> = input.split_ascii_whitespace().collect();
        let result = session.command(&words);
        write!(out, "{result}\n{}.\n", session.state()).unwrap();
        out.flush().unwrap();
    }
}
