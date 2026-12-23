//! The Rust side of tools/parity_tree.py. For each NUL-separated source, one JSON-free line per
//! question, in Rust `Debug` form.
use std::io::{Read, Write};
use telos_core::{Diagnostic, Source};
use telos_syntax::{ParseOptions, layout, library, parse, parse_module_with, prelude};

fn refused(d: &Diagnostic) -> String {
    format!("refused {:?} {} {:?} {:?}", d.phase, d.code, d.message, d.span)
}

fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    writeln!(out, "wait\t{:?}", prelude::wait()).unwrap();
    writeln!(out, "file\t{:?}", library::declarations()).unwrap();
    writeln!(out, "iterate\t{:?}", library::iterate_declarations(1000)).unwrap();
    let sources: Vec<&str> = input.split('\0').collect();
    let mut previous: Option<Source> = None;
    for text in sources {
        let source = Source::new("t", text).unwrap();
        let options = ParseOptions::default().at_base(7);
        match parse_module_with(&source, options) {
            Ok(m) => writeln!(out, "module\t{m:?}").unwrap(),
            Err(d) => writeln!(out, "module\t{}", refused(&d)).unwrap(),
        }
        let mut shallow = ParseOptions::default();
        shallow.max_depth = 4;
        match parse_module_with(&source, shallow) {
            Ok(m) => writeln!(out, "shallow\tok {}", m.program.decls.len()).unwrap(),
            Err(d) => writeln!(out, "shallow\t{}", refused(&d)).unwrap(),
        }
        match layout::tokens(&source) {
            Ok(ts) => {
                write!(out, "layout\t").unwrap();
                for t in ts {
                    write!(out, "{:?}/{}/{}/{} ", t.text, t.role.constructor(), t.breaks, t.adjacent).unwrap();
                }
                writeln!(out).unwrap();
            }
            Err(d) => writeln!(out, "layout\t{}", refused(&d)).unwrap(),
        }
        if let Ok(mut p) = parse(&source) {
            let file = library::link(&mut p);
            let added = library::link_iterate(&mut p);
            writeln!(out, "linked\t{file} {added:?} {p:?}").unwrap();
        } else {
            writeln!(out, "linked\t-").unwrap();
        }
        let kept = previous.as_ref().map_or(false, |p| layout::preserves(p, &source));
        writeln!(out, "preserves\t{kept}").unwrap();
        previous = Some(source);
    }
}
