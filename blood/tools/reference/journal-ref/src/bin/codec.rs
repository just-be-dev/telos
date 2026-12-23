//! The Rust reference for blood/journal/codec_dump.blood: the same lines in, the same lines out.
//! `codec journals SEED RUNS` prints the records of real journals, as input lines, instead.
//!
//! `Record` is private to telos-journal, so its modules are compiled here once more, from the same
//! files. Every record is also given to `DurableRun::recover`, which must refuse the same ones with
//! the same words.
use std::io::{BufRead, Write};

use telos::{Family, HostValue, Int};
use telos_core::Source;
use telos_journal::{Binding, DurableProgram, DurableRun, JournalError, MemoryStore, OperationClass, PendingOperation, RunId, Status, Store};

#[allow(dead_code)]
#[path = "../../../../../../crates/telos-journal/src/codec.rs"]
mod codec;
#[allow(dead_code)]
#[path = "../../../../../../crates/telos-journal/src/id.rs"]
mod id;
#[allow(dead_code)]
#[path = "../../../../../../crates/telos-journal/src/record.rs"]
mod record;
#[allow(dead_code)]
#[path = "../../../../../../crates/telos-journal/src/sha256.rs"]
mod sha256;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex")).collect()
}

fn accepted(shown: &str, again: &[u8], bytes: &[u8]) -> String {
    if again == bytes { format!("ok {}", hex(shown.as_bytes())) } else { format!("differs {}", hex(again)) }
}

fn value(bytes: &[u8]) -> String {
    match telos_journal::codec::decode_value(bytes) {
        Ok(v) => accepted(&v.to_string(), &telos_journal::codec::encode_value(&v).expect("encodes"), bytes),
        Err(e) => format!("err {}", hex(e.to_string().as_bytes())),
    }
}

fn record(program: &DurableProgram, bytes: &[u8]) -> String {
    let decoded = record::Record::decode(bytes);
    let mut store = MemoryStore::new();
    store.append(0, bytes).expect("appends");
    let public = match DurableRun::recover(program, store, &[]) {
        Err(JournalError::Codec(e)) => Some(e.to_string()),
        _ => None,
    };
    assert_eq!(public, decoded.as_ref().err().map(ToString::to_string), "recover and decode agree");
    match decoded {
        Ok(r) => accepted(&r.describe(), &r.encode().expect("encodes"), bytes),
        Err(e) => format!("err {}", hex(e.to_string().as_bytes())),
    }
}

/// The text read as each kind of ID: the ID shown again, or the message.
fn ids(text: &str) -> String {
    fn one<T: std::str::FromStr<Err = String> + ToString>(text: &str) -> String {
        match text.parse::<T>() {
            Ok(x) => format!("+{}", hex(x.to_string().as_bytes())),
            Err(e) => format!("-{}", hex(e.as_bytes())),
        }
    }
    let run = RunId::new(text).map_or_else(|| "-".to_owned(), |r| format!("+{}", hex(r.to_string().as_bytes())));
    [
        run,
        one::<telos_journal::TaskPath>(text),
        one::<telos_journal::OpId>(text),
        one::<telos_journal::Digest>(text),
        one::<telos_journal::Correlation>(text),
    ]
    .join(" ")
}

// --- real journals ---------------------------------------------------------------------------------

const RICH: &str = r"
type Shape = | Dot | Circle(Float) | Pair(Shape, Shape) | Label(String)
type Row = { name: String, at: Range, size: Float, parts: List<(Int, String?)>, shape: Shape }
error Lost(id: Int, why: String)

effect Ask =
    | Row(row: Row) -> Result<Row, Lost>
    | Next(row: Row, n: Int) -> (Row, Bool)

fn main(row: Row, n: Int) -> Result<(Row, List<Row>), Lost> requires Ask {
    let first = Ask.Row(row)!
    let (second, _) = Ask.Next(first, 100 / n)
    let third = Ask.Row(second)!
    (third, [first, second])
}
";
const TASKS: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

error Boom

fn main() requires Log {
    Task.scope(fn {
        let b = Task.Fork(fn {
            bracket(fn { Log.Ev("acq") }, fn(_) { Log.Ev("rel") }, fn(_) { Log.Ev("use") })
        })
        let c = Task.Fork(fn { Log.Ev("c") })
        let a = Task.Fork(fn {
            Log.Ev("a")
            Boom
        })
        (a.Join!, b.Join, c.Join)
    })!
}
"#;
const CHOICE: &str = include_str!("../../../../../../conformance/extensions/pending/concurrency/selective-waiting.telos");

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) % n
    }

    fn int(&mut self) -> Int {
        let digits: String = (0..1 + self.below(30)).map(|_| char::from(b'0' + u8::try_from(self.below(10)).expect("digit"))).collect();
        Int::parse(&format!("{}{digits}", if self.below(2) == 0 { "-" } else { "" })).expect("an Int")
    }

    fn text(&mut self) -> HostValue {
        let parts = ["a", "é", ";", "漢", "\n", "\"", "😀", "3:x", "\0", " "];
        HostValue::string(&(0..self.below(9)).map(|_| parts[usize::try_from(self.below(10)).expect("index")]).collect::<String>())
    }

    fn float(&mut self) -> HostValue {
        let x = f64::from_bits(self.below(u64::MAX));
        HostValue::Float(if x.is_finite() { x } else { -0.0 })
    }

    fn shape(&mut self, depth: u64) -> HostValue {
        let (tag, fields) = match self.below(if depth == 0 { 3 } else { 5 }) {
            0 => ("Dot", vec![]),
            1 => ("Circle", vec![self.float()]),
            2 => ("Label", vec![self.text()]),
            _ => ("Pair", vec![self.shape(depth - 1), self.shape(depth - 1)]),
        };
        HostValue::Variant { family: Family::Named("Shape".into()), tag: tag.into(), fields }
    }

    fn row(&mut self) -> HostValue {
        let parts = (0..self.below(4))
            .map(|_| {
                let note = if self.below(2) == 0 { HostValue::none() } else { HostValue::some(self.text()) };
                HostValue::Tuple(vec![HostValue::Int(self.int()), note])
            })
            .collect();
        let fields = [
            ("name", self.text()),
            ("at", HostValue::Range { first: self.int(), last: self.int() }),
            ("size", self.float()),
            ("parts", HostValue::List(parts)),
            ("shape", self.shape(4)),
        ];
        HostValue::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    fn answer(&mut self, op: &PendingOperation) -> HostValue {
        match op.operation.as_str() {
            "Row" if self.below(5) == 0 => HostValue::err(HostValue::error("Lost", vec![HostValue::Int(self.int()), self.text()])),
            "Row" => HostValue::ok(self.row()),
            "Next" => HostValue::Tuple(vec![self.row(), HostValue::Bool(self.below(2) == 0)]),
            "Receive" => self.text(),
            _ => HostValue::Unit,
        }
    }
}

fn load(text: &str) -> DurableProgram {
    DurableProgram::load(&Source::new("journal.telos", text).expect("source")).expect("loads")
}

/// The journal of one run under random answers, dispatches, batches and cancellations.
fn journal(rng: &mut Rng, program: &DurableProgram, effect: &str, args: &[HostValue]) -> Vec<Vec<u8>> {
    let classes = [OperationClass::Observation, OperationClass::Command, OperationClass::Wait];
    let bindings = [Binding::new(effect, "v-é", classes[usize::try_from(rng.below(3)).expect("index")])];
    let id = RunId::new(&format!("run-{}", rng.below(1_000_000))).expect("run ID");
    let mut store = MemoryStore::new();
    let (mut run, mut status) = DurableRun::start(program, store.clone(), id, "main", args, &bindings).expect("starts");
    while let Status::Waiting(_) = status {
        let pending = run.pending();
        let op = &pending[usize::try_from(rng.below(pending.len() as u64)).expect("index")];
        if rng.below(4) == 0 {
            run.begin_dispatch(&op.correlation).expect("dispatches");
        }
        status = match rng.below(12) {
            0 => run.cancel(&op.correlation).expect("cancels"),
            1..=4 if pending.len() > 1 => {
                let all: Vec<_> = pending.iter().map(|p| (p.correlation.clone(), rng.answer(p))).collect();
                run.answer_together(&all).expect("answers")
            }
            _ => run.answer(&op.correlation, &rng.answer(op)).expect("answers"),
        };
    }
    store.records().expect("records")
}

fn journals(seed: u64, runs: u64, out: &mut impl Write) {
    let rng = &mut Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let programs = [load(RICH), load(TASKS), load(CHOICE)];
    for i in 0..runs {
        let records = match i % 4 {
            2 => journal(rng, &programs[1], "Log", &[]),
            3 => journal(rng, &programs[2], "Wait", &[]),
            _ => {
                // Dividing by zero ends the run with a defect.
                let n = if rng.below(4) == 0 { HostValue::int(0) } else { HostValue::int(7) };
                let row = rng.row();
                journal(rng, &programs[0], "Ask", &[row, n])
            }
        };
        for r in records {
            writeln!(out, "r {}", hex(&r)).expect("writes");
        }
    }
}

fn main() {
    // Rust drops, compares and debug-prints a nested value recursively: 200,000 levels need room.
    std::thread::Builder::new().stack_size(4 << 30).spawn(run).expect("thread").join().expect("joins");
}

fn run() {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "journals") {
        journals(args[1].parse().expect("seed"), args[2].parse().expect("runs"), &mut out);
        return;
    }
    let program = load("fn main() -> Int {\n    1\n}\n");
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("reads");
        let (kind, data) = line.split_once(' ').expect("KIND HEX");
        let bytes = unhex(data);
        let answer = match kind {
            "v" => value(&bytes),
            "r" => record(&program, &bytes),
            _ => ids(std::str::from_utf8(&bytes).expect("UTF-8")),
        };
        writeln!(out, "{answer}").expect("writes");
    }
}
