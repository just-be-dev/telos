//! One loaded [`Program`] serves many runs: one after another, and interleaved (a
//! host steps run A, then run B, then A again). Every run has its own heap, so
//! nothing a run caches may be read by another. These entries allocate their scopes
//! in different orders, so a location or environment pointer from one run's heap
//! names a different binding in another's; each must still read and write its own
//! bindings, under every collection policy and step budget, on the optimized and
//! the unoptimized fast path.

use telos_core::Source;
use telos_runtime::int::Int;
use telos_runtime::value::{Value, format_value};
use telos_runtime::{Collection, Limits, Program, Run, Step};

fn program(text: &str) -> Program {
    let source = Source::new("reuse", text).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

/// Free-name reads (closures, a clause reading its handler's setup), assignments to
/// outer `mut` bindings (from a clause and from a lambda), host requests between
/// them, and loops that allocate enough to collect. `pad` allocates a scope early, to
/// shift every later allocation of the run.
const ENTRIES: &str = "\
effect Ask =
    | Get(n: Int) -> Int
effect Acc =
    | Put(n: Int) -> Int
effect Host =
    | Ping(n: Int) -> Int
impl adding(a: Int) for Ask {
    Get(n) => a + n
}
impl keeping(a: Int) for Acc {
    mut total = a
    Put(n) => {
        total = total + n
        total
    }
    return(v) => (v, total)
}
fn mk(a: Int) { fn(b: Int) { fn(c: Int) { a + b + c } } }
fn pad(z: Int) -> Int { let f = fn { z }\n 0 }
fn read_closure_a() { let mid = mk(1)\n let p = pad(500)\n let inner = mid(2)\n inner(3) }
fn read_closure_b() { let p = pad(500)\n let q = pad(600)\n let mid = mk(1)\n let inner = mid(2)\n inner(3) }
fn asks() -> Int requires Ask { let p = pad(500)\n Ask.Get(1) }
fn read_clause_a() -> Int { asks() given adding(10) }
fn asks_late() -> Int requires Ask { Ask.Get(2) }
fn read_clause_b() -> Int { let p = pad(700)\n asks_late() given adding(20) }
fn padm(z: Int, w: Int) -> Int { mut m = w\n let f = fn { z + m }\n 0 }
fn puts() -> Int requires Acc { let p = padm(7, 70)\n Acc.Put(1) + Acc.Put(2) }
fn write_clause_a() { puts() given keeping(100) }
fn puts_late() -> Int requires Acc { Acc.Put(5) }
fn write_clause_b() { let p = padm(9, 90)\n puts_late() given keeping(1) }
fn write_lambda() -> Int {
    let p = pad(3)
    mut n = 0
    let bump = fn(d: Int) { n = n + d }
    bump(2)
    bump(5)
    n
}
fn host_mixed() -> Int requires Host {
    let mid = mk(Host.Ping(1))
    let p = pad(500)
    let inner = mid(Host.Ping(10))
    let (v, total) = Acc.Put(Host.Ping(20)) given keeping(Host.Ping(30))
    inner(3) + v * 1000 + total
}
effect Counter =
    | Next -> Int
impl tail() for Counter {
    mut seen = 0
    Next, resume => {
        seen = seen + 1
        resume(seen)
    }
    return(v) => (seen, v)
}
impl branchy() for Counter {
    mut n = 0
    Next, resume => {
        n = n + 1
        n > 2 ? { resume(n) + 1000 } ?? { resume(n) }
    }
}
fn deep(n: Int) -> Int requires Counter { n == 0 ? { 0 } ?? { Counter.Next + deep(n - 1) } }
fn resume_branchy() { deep(5) given branchy() }
fn resume_nested() { (deep(4) given branchy()) given tail() }
fn gc_loop() -> Int {
    mut t = 0
    for i in 0..200 {
        let p = pad(i)
        let f = mk(i)
        let g = f(1)
        t = t + g(2)
    }
    t
}
fn gc_clause_loop() -> Int {
    mut t = 0
    for i in 0..100 {
        let p = pad(i)
        let (v, total) = Acc.Put(i) + Acc.Put(1) given keeping(i)
        t = t + v * 7 + total
    }
    t
}
";

const NAMES: [&str; 12] = [
    "read_closure_a",
    "read_closure_b",
    "read_clause_a",
    "read_clause_b",
    "write_clause_a",
    "write_clause_b",
    "write_lambda",
    "host_mixed",
    "gc_loop",
    "gc_clause_loop",
    "resume_branchy",
    "resume_nested",
];

/// A run a host drives step by step: what it requested, then how it ended.
struct Driven {
    run: Run,
    seen: Vec<String>,
    done: bool,
}

impl Driven {
    fn start(p: &Program, entry: &str, limits: Limits) -> Self {
        let run = p.start_with(entry, vec![], limits).expect("starts");
        Self { run, seen: Vec::new(), done: false }
    }

    /// One `step` with `budget`, answering a host request with its argument plus one.
    fn step(&mut self, budget: u64) {
        if self.done {
            return;
        }
        let end = match self.run.step(budget) {
            Step::Paused => return,
            Step::Done(v) => format!("done {}", format_value(&v)),
            Step::Failed(d) => format!("failed {} {}", d.code, d.message),
            Step::Cancelled => "cancelled".into(),
            Step::Suspended { token, request } => {
                let args: Vec<String> = request.args.iter().map(format_value).collect();
                self.seen.push(format!("{}.{}({})", request.effect, request.op, args.join(", ")));
                let answer = match request.args.first() {
                    Some(Value::Int(n)) => Value::Int(n.add(&Int::from(1))),
                    _ => Value::Unit,
                };
                match self.run.complete(token, answer) {
                    Ok(()) => return,
                    Err(d) => format!("complete: {} {}", d.code, d.message),
                }
            }
        };
        self.seen.push(end);
        self.done = true;
    }

    fn finish(mut self, budget: u64) -> Vec<String> {
        while !self.done {
            self.step(budget);
        }
        self.seen
    }
}

fn alone(p: &Program, entry: &str, limits: Limits, budget: u64) -> Vec<String> {
    Driven::start(p, entry, limits).finish(budget)
}

const BUDGETS: [u64; 4] = [1, 3, 50, u64::MAX];
const COLLECTIONS: [Collection; 3] =
    [Collection::Adaptive, Collection::EverySafePoint, Collection::Never];

fn limits(collection: Collection) -> Limits {
    Limits { collection, ..Limits::default() }
}

/// What each entry does on its own, by the reference tree walker on a fresh program.
fn expected() -> Vec<Vec<String>> {
    NAMES
        .iter()
        .map(|e| alone(&program(ENTRIES).reference(), e, Limits::default(), u64::MAX))
        .collect()
}

/// The engines under test, each one `Program` shared by every run below.
fn engines() -> [(&'static str, Program); 2] {
    let p = program(ENTRIES);
    let unoptimized = p.unoptimized();
    [("optimized", p), ("unoptimized", unoptimized)]
}

#[test]
fn entries_agree_with_the_reference_alone() {
    let want = expected();
    assert_eq!(want[0], ["done 6"]);
    assert_eq!(want[1], ["done 6"]);
    assert_eq!(want[2], ["done 11"]);
    assert_eq!(want[3], ["done 22"]);
    assert_eq!(want[4], ["done (204, 103)"]);
    assert_eq!(want[5], ["done (6, 6)"]);
    assert_eq!(want[6], ["done 7"]);
    assert_eq!(
        want[7],
        ["Host.Ping(1)", "Host.Ping(10)", "Host.Ping(30)", "Host.Ping(20)", "done 52068"]
    );
    assert_eq!(want[8], ["done 20703"]);
    assert_eq!(want[9], ["done 152308"]);
    assert_eq!(want[10], ["done 3015"]);
    assert_eq!(want[11], ["done (0, 2010)"]);
    for (engine, p) in engines() {
        for (entry, want) in NAMES.iter().zip(&want) {
            for collection in COLLECTIONS {
                for budget in BUDGETS {
                    let got = alone(&p.clone(), entry, limits(collection), budget);
                    assert_eq!(&got, want, "{engine} {entry} {collection:?} budget {budget}");
                }
            }
        }
    }
}

/// Every entry after every other on one program: a run starts where the last one
/// left its caches.
#[test]
fn sequential_runs_share_one_program() {
    let want = expected();
    for (engine, p) in engines() {
        for collection in COLLECTIONS {
            for budget in BUDGETS {
                for (i, first) in NAMES.iter().enumerate() {
                    for (j, second) in NAMES.iter().enumerate() {
                        let a = alone(&p, first, limits(collection), budget);
                        let b = alone(&p, second, limits(collection), budget);
                        let at = format!("{engine} {collection:?} budget {budget}");
                        assert_eq!(a, want[i], "{at}: {first} before {second}");
                        assert_eq!(b, want[j], "{at}: {second} after {first}");
                    }
                }
            }
        }
    }
}

/// Two runs of one program alive at once, stepped in turn: each step of one runs
/// right after a step of the other, in both orders, with GC in either.
#[test]
fn interleaved_runs_share_one_program() {
    let want = expected();
    for (engine, p) in engines() {
        for collection in COLLECTIONS {
            for budget in BUDGETS {
                for (i, first) in NAMES.iter().enumerate() {
                    for (j, second) in NAMES.iter().enumerate() {
                        let mut a = Driven::start(&p, first, limits(collection));
                        let mut b = Driven::start(&p, second, limits(collection));
                        while !(a.done && b.done) {
                            a.step(budget);
                            b.step(budget);
                        }
                        let at = format!("{engine} {collection:?} budget {budget}");
                        assert_eq!(a.seen, want[i], "{at}: {first} interleaved with {second}");
                        assert_eq!(b.seen, want[j], "{at}: {second} interleaved with {first}");
                    }
                }
            }
        }
    }
}

/// Three runs at different points of the same entries, and a clone of the program
/// (which shares its compiled functions) running between them.
#[test]
fn staggered_runs_and_clones() {
    let want = expected();
    for (engine, p) in engines() {
        let clone = p.clone();
        for budget in [1, 2, 7] {
            for (i, entry) in NAMES.iter().enumerate() {
                let mut runs = vec![
                    Driven::start(&p, entry, limits(Collection::EverySafePoint)),
                    Driven::start(&clone, NAMES[(i + 3) % NAMES.len()], Limits::default()),
                ];
                for _ in 0..5 {
                    runs[0].step(budget);
                }
                runs.push(Driven::start(&p, NAMES[(i + 5) % NAMES.len()], Limits::default()));
                while runs.iter().any(|r| !r.done) {
                    for r in runs.iter_mut().rev() {
                        r.step(budget);
                    }
                    // A run that starts and ends while the others are paused.
                    let _ = alone(&clone, "read_clause_b", Limits::default(), budget);
                }
                let at = format!("{engine} budget {budget} {entry}");
                assert_eq!(runs[0].seen, want[i], "{at}");
                assert_eq!(runs[1].seen, want[(i + 3) % NAMES.len()], "{at}");
                assert_eq!(runs[2].seen, want[(i + 5) % NAMES.len()], "{at}");
            }
        }
    }
}

/// The shapes the telos-191 audit found reading or writing another run's binding,
/// each pair on a fresh program, one run after the other and interleaved.
#[test]
fn audit_shapes_on_a_fresh_program() {
    let pairs = [
        ("read_clause_a", "read_clause_b"),
        ("write_clause_a", "write_clause_b"),
        ("read_closure_a", "read_closure_b"),
        ("resume_branchy", "resume_nested"),
    ];
    let want = |e: &str| alone(&program(ENTRIES).reference(), e, Limits::default(), u64::MAX);
    for (x, y) in pairs {
        for (first, second) in [(x, y), (y, x)] {
            for budget in [1, u64::MAX] {
                let p = program(ENTRIES);
                assert_eq!(alone(&p, first, Limits::default(), budget), want(first));
                assert_eq!(
                    alone(&p, second, Limits::default(), budget),
                    want(second),
                    "{second} after {first}"
                );
                let p = program(ENTRIES);
                let mut a = Driven::start(&p, first, Limits::default());
                let mut b = Driven::start(&p, second, Limits::default());
                while !(a.done && b.done) {
                    a.step(budget);
                    b.step(budget);
                }
                assert_eq!(
                    a.seen,
                    want(first),
                    "{first} interleaved with {second}, budget {budget}"
                );
                assert_eq!(
                    b.seen,
                    want(second),
                    "{second} interleaved with {first}, budget {budget}"
                );
            }
        }
    }
}
