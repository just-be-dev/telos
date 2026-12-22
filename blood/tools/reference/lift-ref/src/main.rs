//! The Rust reference for blood/cli/lift.blood: the program after each AST-to-AST pass of
//! telos-check, over many source files.
//!
//!     lift-ref [--hex] --list FILE-OF-PATHS     one block per file, on standard output
//!     lift-ref --admit --list FILE-OF-PATHS     only what `admit` and `prepare` return
//!     lift-ref --show ARTIFACT                  the tree of an artifact, for reading a difference
//!
//! Every line of a block starts with `<` (an input the checker produced, which the Blood side
//! reads instead of computing), `>` (a result, which both sides print and must agree on) or
//! `file`. Programs are artifacts of telos-ir: their length and FNV-1a hash, or their bytes
//! with `--hex`. See tools/parity_lift.py.
#![allow(dead_code, unused_imports, unreachable_pub, clippy::all)]

include!(concat!(env!("OUT_DIR"), "/src/lib.rs"));

use checker::members::Expansion;
use std::fmt::Write as _;
use telos_core::{Diagnostic, Source, Span};
use telos_ir::{CheckedProgram, Completion, artifact};
use telos_syntax::ast::{self, Block, Decl, Expr, ExprKind, FnDecl, Ident, Requires, Stmt, StmtKind};

struct Out {
    text: String,
    hex: bool,
}

fn bytes(program: &Program) -> Vec<u8> {
    artifact::encode(&CheckedProgram::new(program.clone(), Completion::Checked(vec![]))).expect("encodes")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn sp(s: Span) -> String {
    format!("{}:{}", s.start, s.end)
}

fn plain(s: &str) -> String {
    s.replace(['\n', '\t'], " ")
}

impl Out {
    fn line(&mut self, text: impl AsRef<str>) {
        self.text.push_str(text.as_ref());
        self.text.push('\n');
    }

    fn program(&mut self, stage: &str, p: &Program) {
        self.artifact(stage, &CheckedProgram::new(p.clone(), Completion::Checked(vec![])));
    }

    fn artifact(&mut self, stage: &str, p: &CheckedProgram) {
        let b = artifact::encode(p).expect("encodes");
        if self.hex {
            return self.line(format!("> {stage}\t{}", hex(&b)));
        }
        let hash = b.iter().fold(0xCBF2_9CE4_8422_2325_u64, |h, x| (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01B3));
        self.line(format!("> {stage}\t{}\t{hash}", b.len()));
    }

    fn diagnostics(&mut self, ds: &[Diagnostic]) {
        for d in ds {
            self.line(format!("> diagnostic\t{}\t{}\t{}", d.code, d.span.map(sp).unwrap_or_default(), plain(&d.message)));
        }
    }

    /// The bookkeeping of synthetic sites, which decides the spans of later copies.
    fn sites(&mut self, m: &Expansion) {
        let mut all: Vec<_> = m.origins.iter().map(|(a, b)| (a.start, a.end, *b)).collect();
        all.sort_by_key(|(a, b, _)| (*a, *b));
        let shown: Vec<_> = all.iter().map(|(a, b, o)| format!("{a}:{b}={}", sp(*o))).collect();
        self.line(format!("> sites\t{}\t{}", m.count, shown.join(" ")));
    }
}

fn holder(name: &str, span: Span, body: Vec<Stmt>, requires: Option<Requires>) -> Decl {
    let body = Block { stmts: body, span };
    let name = Ident { name: name.to_owned(), span };
    Decl::Fn(FnDecl { name, type_params: vec![], params: vec![], ret: None, requires, body, span })
}

/// What the checker recorded for the member passes, for the Blood side to read.
fn expansion(out: &mut Out, m: &Expansion) {
    let at = |s: &Span| (s.start, s.end);
    out.line(format!("< count\t{}", m.count));
    let mut origins: Vec<_> = m.origins.iter().collect();
    origins.sort_by_key(|(k, _)| at(k));
    for (k, v) in origins {
        out.line(format!("< origin\t{}\t{}", sp(*k), sp(*v)));
    }
    let mut dots: Vec<_> = m.dots.iter().collect();
    dots.sort_by_key(|(k, _)| at(k));
    for (k, v) in dots {
        let ExprKind::Member { object, name } = v else { panic!("a dot is a member") };
        let ExprKind::TypePath(_, family) = &object.kind else { panic!("of a family") };
        out.line(format!("< dot\t{}\t{family}\t{}", sp(*k), name.name));
    }
    let mut requests: Vec<_> = m.requests.iter().collect();
    requests.sort_by_key(|(k, _)| at(k));
    for (k, v) in requests {
        out.line(format!("< request\t{}\t{v}", sp(*k)));
    }
    let mut templates: Vec<_> = m.rows.templates.keys().collect();
    templates.sort();
    for t in templates {
        out.line(format!("< template\t{t}"));
    }
    for (id, d) in &m.rows.calls {
        let sites: Vec<_> = d.sites.iter().map(|s| sp(*s)).collect();
        out.line(format!("< call\t{id}\t{}\t{}\t{}\t{}", d.name, d.family, d.key, sites.join(" ")));
    }
    let mut trees = Program { decls: vec![] };
    let mut arms: Vec<_> = m.arms.iter().collect();
    arms.sort_by_key(|(k, _)| at(k));
    for (k, v) in arms {
        let e = Expr { kind: ExprKind::Match(Box::new(v.clone())), span: *k };
        trees.decls.push(holder("", *k, vec![Stmt { kind: StmtKind::Expr(e), span: *k }], None));
    }
    let zero = Span::new(0, 0);
    for (name, needs) in &m.rows.inferred {
        let requires = Requires {
            effects: Some(needs.iter().map(|(n, _)| Ident { name: n.clone(), span: zero }).collect()),
            args: needs.iter().map(|(_, a)| a.clone()).collect(),
            bindings: vec![None; needs.len()].into(),
            spreads: Box::default(),
            span: zero,
        };
        trees.decls.push(holder(name, zero, vec![], Some(requires)));
    }
    if !trees.decls.is_empty() {
        out.line(format!("< trees\t{}", hex(&bytes(&trees))));
    }
}

fn plans(out: &mut Out, plans: &provisions::Plans) {
    let mut all: Vec<_> = plans.iter().collect();
    all.sort_by_key(|(s, _)| (s.start, s.end));
    for (s, p) in all {
        let order: Vec<_> = p.order.iter().map(ToString::to_string).collect();
        out.line(format!("< plan\t{}\t{}\t{}", sp(*s), order.join(" "), p.effects.join(" ")));
    }
}


fn wraps(out: &mut Out, all: &[CanonicalWrap]) {
    for w in all {
        out.line(format!("< wrap\t{}", sp(w.span)));
        for l in &w.layers {
            out.line(match l {
                EvidenceLayer::Canonical(n) => format!("< canonical\t{n}"),
                EvidenceLayer::Adapter { arity, mapping } => {
                    let pairs: Vec<_> = mapping.iter().map(|(a, b)| format!("{a}\t{b}")).collect();
                    format!("< adapter\t{arity}\t{}", pairs.join("\t"))
                }
                EvidenceLayer::Bind { name, alias } => format!("< bind\t{name}\t{alias}"),
                EvidenceLayer::Recursive { alias, slot } => format!("< recursive\t{alias}\t{slot}"),
                EvidenceLayer::Forward { alias, slot } => format!("< forward\t{alias}\t{slot}"),
                EvidenceLayer::Rebind { source, effect } => {
                    let (kind, at, slot) = match source {
                        EvidenceSource::With(at, e) => ("with", at, e),
                        EvidenceSource::Incoming(at, e) => ("incoming", at, e),
                    };
                    format!("< rebind\t{kind}\t{}\t{slot}\t{effect}", sp(*at))
                }
            });
        }
    }
}

fn labels(out: &mut Out, all: &[report::LabelUse]) {
    for u in all {
        out.line(format!("< label\t{}\t{}\t{}", u.owner, u.field, u.call.map(sp).unwrap_or_default()));
    }
}

/// `check_rows`, printing the state between the passes. The loop is the reference's
/// (`lib.rs`), which cannot be observed from outside.
fn rows(out: &mut Out, mut state: lift::Lifted) -> (Program, CheckReport, provisions::Plans, Expansion) {
    for depth in 0..=64 {
        let (mut report, plan, members) = checker::Checker::new(&state.program)
            .with_lift(state.diagnostics.clone(), state.includes.clone(), state.library.clone(), state.members.clone())
            .run();
        out.line("< checked");
        expansion(out, &members);
        out.line("< specialize");
        if depth == 64 {
            report.status = Status::Rejected;
        } else if state.diagnostics.is_empty() && members.specialize_rows(&mut state) {
            out.line("> again");
            out.program("specialized", &state.program);
            out.diagnostics(&state.diagnostics);
            out.sites(&state.members);
            if state.diagnostics.is_empty() {
                continue;
            }
            report.diagnostics.append(&mut state.diagnostics);
            report.status = Status::Rejected;
        }
        return (state.program, report, plan, members);
    }
    unreachable!()
}

fn one(out: &mut Out, path: &str) {
    out.line(format!("file\t{path}"));
    let Ok(text) = std::fs::read_to_string(path) else { return out.line("< unreadable") };
    let Ok(source) = Source::new(path, text) else { return out.line("< unreadable") };
    let Ok(parsed) = telos_syntax::parse(&source) else { return out.line("< syntax") };
    out.line("< lift");
    let mut linked = parsed.clone();
    telos_syntax::library::link(&mut linked);
    let lifted = lift::lift(&linked);
    out.program("lift", &lifted.program);
    out.diagnostics(&lifted.diagnostics);
    for (name, list) in &lifted.includes {
        out.line(format!("> includes\t{name}\t{}", list.join(" ")));
    }
    out.line(format!("> library\t{}", lifted.library.join(", ")));
    out.sites(&lifted.members);

    let (mut program, report, plan, members) = rows(out, lifted);
    plans(out, &plan);
    out.line("< finish");
    members.remove_templates(&mut program);
    members.apply(&mut program);
    provisions::lower(&mut program, &plan);
    out.program("lowered", &program);
    out.line(format!("< status\t{}", report.status.as_str()));
    // `admit` stops at a rejected program. The two passes are defined on its report too, which
    // gives mutated programs something to compare.
    wraps(out, &report.elaboration.canonical);
    labels(out, &report.elaboration.labels);
    out.line("< elaborate");
    let program = lift::install_canonical(program, &report.elaboration.canonical);
    out.program("canonical", &program);
    let program = labels::specialize(program, &report.elaboration.labels);
    out.program("labels", &program);
    if report.status != Status::Rejected {
        let loaded = admit(parsed.clone(), LoadPolicy::AllowIncomplete).expect("admitted");
        assert_eq!(loaded.program(), &program, "the dump follows admit");
    }
    unchecked(out, &parsed);
}

/// `prepare_provisions`, the entry point of the unchecked runtime (`lib.rs`), pass by pass.
fn unchecked(out: &mut Out, parsed: &Program) {
    let mut result = parsed.clone();
    if provisions::has_lists(&mut result) || checker::members::present(&mut result) {
        out.line("< prepare");
        let (program, report, plan, members) = rows(out, lift::lift(&result));
        plans(out, &plan);
        out.line("< finish");
        if program.decls.iter().any(|d| d.name().name.starts_with("#members:")) {
            result = program;
        }
        members.remove_templates(&mut result);
        out.line(format!("< status\t{}", report.status.as_str()));
        if report.status == Status::Rejected {
            return;
        }
        members.apply(&mut result);
        provisions::lower(&mut result, &plan);
    }
    out.line("< constructors");
    match prepare_constructors(result) {
        Ok(p) => {
            let whole = prepare(parsed).expect("prepares");
            assert_eq!(whole.program(), &p, "the dump follows prepare");
            out.program("prepared", &p);
        }
        Err(d) => out.diagnostics(&[d]),
    }
}

/// The two entry points as a whole, with the completions of the admitted program.
fn whole(out: &mut Out, path: &str) {
    out.line(format!("file\t{path}"));
    let Ok(text) = std::fs::read_to_string(path) else { return out.line("< unreadable") };
    let Ok(source) = Source::new(path, text) else { return out.line("< unreadable") };
    let Ok(parsed) = telos_syntax::parse(&source) else { return out.line("< syntax") };
    match admit(parsed.clone(), LoadPolicy::AllowIncomplete) {
        Ok(loaded) => {
            let insertions = loaded.elaboration().insertions.iter().map(compile::insertion).collect();
            out.artifact("admitted", &CheckedProgram::new(loaded.program().clone(), Completion::Checked(insertions)));
        }
        Err(e) => out.line(format!("> refused\t{}", plain(&e.message()))),
    }
    match prepare(&parsed) {
        Ok(p) => out.program("prepared", p.program()),
        Err(d) => out.line(format!("> refused\t{}", plain(&d.message))),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, path] = args.as_slice()
        && flag == "--show"
    {
        let p = artifact::decode(&std::fs::read(path).expect("reads"), &artifact::Limits::default()).expect("decodes");
        println!("{:#?}", p.program());
        return;
    }
    let list = args.iter().position(|a| a == "--list").map(|i| &args[i + 1]).expect("--list FILE");
    let run_one = if args.iter().any(|a| a == "--admit") { whole } else { one };
    let mut out = Out { text: String::new(), hex: args.iter().any(|a| a == "--hex") };
    // Deep programs recurse deeply in every pass.
    std::thread::scope(|s| {
        let run = || {
            for path in std::fs::read_to_string(list).expect("list").lines() {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_one(&mut out, path)));
                if done.is_err() {
                    out.line("< panic");
                }
                print!("{}", out.text);
                out.text.clear();
            }
        };
        std::thread::Builder::new().stack_size(1 << 28).spawn_scoped(s, run).expect("thread");
    });
}
