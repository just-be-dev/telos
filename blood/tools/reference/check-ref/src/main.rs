//! What `telos` does not print about a check, for comparisons with the Blood port:
//!
//!     check-ref dump FILE...        every field of CheckReport.signatures and .interfaces, as
//!                                   blood/cli/dump_report.blood prints them
//!     check-ref tree FILE.telosc    a decoded artifact, for reading differences
//!     check-ref bench FILE RUNS     microseconds of each run of the parser, the checker and the
//!                                   compiler in this process, as blood/cli/bench_check.blood
use std::fmt::Write;

use telos_check::interface::{Field, TypeTerm};
use telos_check::{CheckReport, MemberRow};

// The CLI's own module host, so a graph links exactly as `telos check` links it.
#[path = "../../../../../crates/telos-cli/src/input.rs"]
#[allow(dead_code)]
mod input;
#[path = "../../../../../crates/telos-cli/src/modules.rs"]
#[allow(dead_code)]
mod modules;

fn report(file: &str) -> Option<CheckReport> {
    let Ok(modules::Graph::Linked(mut linked)) = modules::load(file, &mut std::io::empty()) else { return None };
    let mut program = telos_syntax::ast::Program { decls: std::mem::take(&mut linked.program.decls) };
    telos_syntax::library::link(&mut program);
    Some(telos_check::check(&program))
}

fn list(items: &[String]) -> String {
    format!("[{}]", items.join(", "))
}

fn opt(s: &Option<String>) -> String {
    s.as_ref().map_or("-".into(), |s| format!("`{s}`"))
}

fn terms(items: &[TypeTerm]) -> String {
    items.iter().map(term).collect::<Vec<_>>().join(", ")
}

fn term(t: &TypeTerm) -> String {
    match t {
        TypeTerm::Int => "Int".into(),
        TypeTerm::Fixed(t) => format!("Fixed({})", t.name()),
        TypeTerm::Float => "Float".into(),
        TypeTerm::String => "String".into(),
        TypeTerm::Bool => "Bool".into(),
        TypeTerm::Unit => "Unit".into(),
        TypeTerm::Never => "Never".into(),
        TypeTerm::Range => "Range".into(),
        TypeTerm::View(v) => format!("View({v})"),
        TypeTerm::Tuple(items) => format!("Tuple({})", terms(items)),
        TypeTerm::List(i) => format!("List({})", term(i)),
        TypeTerm::Option(i) => format!("Option({})", term(i)),
        TypeTerm::Result(ok, errors) => format!("Result({}, {})", term(ok), list(errors)),
        TypeTerm::Error(errors) => format!("Error({})", list(errors)),
        TypeTerm::Record { fields, rest } => {
            let fields: Vec<_> = fields.iter().map(|(n, t)| format!("{n}: {}", term(t))).collect();
            format!("Record({}; {})", fields.join(", "), rest.as_deref().map_or("-".into(), term))
        }
        TypeTerm::Union(name, args) => format!("Union({name}; {})", terms(args)),
        TypeTerm::Var(v) => format!("Var({v})"),
        TypeTerm::Fn { params, result, requires } => {
            format!("Fn({}; {}; {})", terms(params), term(result), list(requires))
        }
        TypeTerm::Capability(e) => format!("Capability({e})"),
        TypeTerm::Internal { kind, text } => format!("Internal({kind}; {text})"),
        TypeTerm::Unknown => "Unknown".into(),
    }
}

fn fields(out: &mut String, indent: &str, what: &str, items: &[Field]) {
    for f in items {
        writeln!(out, "{indent}{what} {}: {} written {}", opt(&f.name), term(&f.ty), opt(&f.written)).unwrap();
    }
}

fn row(r: &MemberRow) -> String {
    format!("({}, {}, {})", r.parameter, r.packed, list(&r.instances))
}

fn dump(r: &CheckReport) -> String {
    let mut out = String::new();
    for (name, s) in &r.signatures {
        writeln!(out, "{name}: {:?} {}", s.kind, s.ty).unwrap();
        writeln!(out, "  params {} result {} effect {}", list(&s.params), opt(&s.result), opt(&s.effect)).unwrap();
        writeln!(out, "  requires {} declared {}", list(&s.requires), s.declared.as_deref().map_or("-".into(), list)).unwrap();
        let callbacks: Vec<_> = s.callback_params.iter().map(usize::to_string).collect();
        writeln!(out, "  callbacks {} vars {}", list(&callbacks), list(&s.type_vars)).unwrap();
        writeln!(out, "  row {} rows {}", s.member_row.as_ref().map_or("-".into(), row), list(&s.member_rows.iter().map(row).collect::<Vec<_>>())).unwrap();
        fields(&mut out, "  ", "param", &s.fields);
        writeln!(out, "  returns {} written {}", s.result_type.as_ref().map_or("-".into(), term), opt(&s.written_result)).unwrap();
        for i in &s.instances {
            writeln!(out, "  instance {}({})", i.effect, terms(&i.args)).unwrap();
        }
    }
    for (name, e) in &r.interfaces.effects {
        writeln!(out, "effect {name}: {} keys {} includes {}", list(&e.type_params), e.keys, list(&e.includes)).unwrap();
        for op in &e.operations {
            writeln!(out, "  op {} -> {} written {}", op.name, term(&op.answer), opt(&op.written_answer)).unwrap();
            fields(&mut out, "    ", "param", &op.params);
        }
    }
    for (name, u) in &r.interfaces.unions {
        writeln!(out, "union {name}: {}", list(&u.type_params)).unwrap();
        for a in &u.alternatives {
            writeln!(out, "  case {}.{}", a.owner, a.name).unwrap();
            fields(&mut out, "    ", "field", &a.fields);
        }
    }
    for (name, a) in &r.interfaces.aliases {
        writeln!(out, "alias {name}: {} = {}", list(&a.type_params), term(&a.target)).unwrap();
    }
    for (name, e) in &r.interfaces.errors {
        writeln!(out, "error {name}").unwrap();
        fields(&mut out, "  ", "field", &e.fields);
    }
    out
}

/// The phases of blood/cli/bench_check.blood. `check` is `telos_check::admit`: the pass and
/// the desugared program it returns, which `compile` then turns into bytes.
fn bench(file: &str, runs: u32) {
    use std::time::Instant;
    let source = telos_core::Source::new(file, std::fs::read_to_string(file).expect("reads")).expect("fits");
    let mut lines = ["parse".to_owned(), "check".to_owned(), "compile".to_owned()];
    let (mut status, mut bytes) = (String::new(), 0);
    let mut add = |i: usize, t: Instant| write!(lines[i], " {:.3}", t.elapsed().as_secs_f64() * 1e6).unwrap();
    for _ in 0..runs {
        let t = Instant::now();
        let Ok(mut program) = telos_syntax::parse(&source) else { return println!("syntax error") };
        telos_syntax::library::link(&mut program);
        add(0, t);
        let t = Instant::now();
        let loaded = telos_check::admit(program, telos_check::LoadPolicy::AllowIncomplete);
        add(1, t);
        match loaded {
            Err(e) => status = e.status.to_string(),
            Ok(loaded) => {
                status = loaded.report().status.to_string();
                if loaded.report().status == telos_check::Status::Verified {
                    let t = Instant::now();
                    let (checked, _) = loaded.into_checked();
                    let artifact = telos_ir::artifact::encode(&checked).expect("encodes");
                    add(2, t);
                    bytes = artifact.len();
                }
            }
        }
    }
    lines.iter().for_each(|l| println!("{l}"));
    println!("result {status} {bytes}");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("dump") => {
            for file in &args[1..] {
                match report(file) {
                    Some(r) => print!("{}", dump(&r)),
                    None => println!("rejected before checking"),
                }
            }
        }
        Some("tree") => {
            let bytes = std::fs::read(&args[1]).expect("reads");
            let program = telos_ir::artifact::decode(&bytes, &telos_ir::artifact::Limits::default()).expect("decodes");
            println!("{program:#?}");
        }
        Some("bench") if args.len() == 3 => bench(&args[1], args[2].parse().expect("a count")),
        _ => {
            eprintln!("usage: check-ref dump FILE... | tree FILE.telosc | bench FILE RUNS");
            std::process::exit(2);
        }
    }
}
