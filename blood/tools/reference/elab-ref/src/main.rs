//! Prints the completions and full-row evidence Rust's checker decided for each program, one
//! line per decision: `elab-ref FILE...`. `telos.elab.main` prints the same for the Blood port.
use telos_check::{RowShape, Target, Wrap};

fn wrap(w: Wrap) -> &'static str {
    match w {
        Wrap::Discard => "Discard",
        Wrap::Ok => "Ok",
        Wrap::Some => "Some",
        Wrap::OkSome => "OkSome",
    }
}

fn main() {
    for file in std::env::args().skip(1) {
        println!("== {file}");
        let text = std::fs::read_to_string(&file).expect("reads");
        let source = telos_core::Source::new(&file, text).expect("small");
        let Ok(mut program) = telos_syntax::parse(&source) else { continue };
        telos_syntax::library::link(&mut program);
        let e = telos_check::check(&program).elaboration;
        for i in &e.insertions {
            let target = match i.target {
                Target::Value => "Value",
                Target::Reply => "Reply",
                Target::Absence => "Absence",
            };
            println!("insert {}..{} {} {target}", i.span.start, i.span.end, wrap(i.wrap));
        }
        for f in &e.row_functions {
            println!("row {f}");
        }
        for r in &e.evidence {
            let shape = match r.shape {
                RowShape::Known(None) => "None",
                RowShape::Known(Some(w)) => wrap(w),
                RowShape::Inherited => "Inherited",
            };
            println!("evidence {}..{} {shape}", r.span.start, r.span.end);
        }
        for s in &e.row_tails {
            println!("tail {}..{}", s.start, s.end);
        }
    }
}
