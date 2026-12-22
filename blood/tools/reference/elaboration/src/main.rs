//! Print what the Rust checker decided beyond the report `telos check --types` shows: the
//! completions and the routed evidence of each file, one line each, as
//! `blood/cli/elaboration.blood` does.
use telos_check::{EvidenceLayer, EvidenceSource, Target, Wrap};
use telos_core::Span;

fn at(s: Span) -> String {
    format!("{}..{}", s.start, s.end)
}

fn source(s: &EvidenceSource) -> String {
    match s {
        EvidenceSource::With(a, e) => format!("with {} {e}", at(*a)),
        EvidenceSource::Incoming(a, e) => format!("incoming {} {e}", at(*a)),
    }
}

fn layer(l: &EvidenceLayer) -> String {
    match l {
        EvidenceLayer::Canonical(n) => format!("canonical {n}"),
        EvidenceLayer::Adapter { arity, mapping } => {
            let all: Vec<_> = mapping.iter().map(|(a, b)| format!("{a}->{b}")).collect();
            format!("adapter {arity} {}", all.join(" "))
        }
        EvidenceLayer::Bind { name, alias } => format!("bind {name} {alias}"),
        EvidenceLayer::Recursive { alias, slot } => format!("recursive {alias} {slot}"),
        EvidenceLayer::Forward { alias, slot } => format!("forward {alias} {slot}"),
        EvidenceLayer::Rebind { source: s, effect } => format!("rebind {} as {effect}", source(s)),
    }
}

fn main() {
    let file = std::env::args().nth(1).expect("a file");
    let text = std::fs::read_to_string(&file).expect("readable");
    let source = telos_core::Source::new(file.as_str(), text.as_str()).expect("small");
    let Ok(program) = telos_syntax::parse(&source) else {
        println!("syntax");
        return;
    };
    let r = telos_check::check(&program);
    for i in &r.elaboration.insertions {
        let wrap = match i.wrap {
            Wrap::Discard => "discard",
            Wrap::Ok => "ok",
            Wrap::Some => "some",
            Wrap::OkSome => "oksome",
        };
        let target = match i.target {
            Target::Value => "value",
            Target::Reply => "reply",
            Target::Absence => "absence",
        };
        println!("insert {} {wrap} {target}", at(i.span));
    }
    for w in &r.elaboration.canonical {
        println!("evidence {}", at(w.span));
        for l in &w.layers {
            println!("  {}", layer(l));
        }
    }
}
