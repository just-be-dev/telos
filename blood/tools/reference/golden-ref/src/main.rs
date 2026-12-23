//! What tools/golden.py compares and no other reference program answers:
//!
//!     golden-ref tree FILE...        the section `tree` of telos.golden.main, a line `tree LENGTH` and LENGTH bytes
//!     golden-ref run FILE.telosc     the commands of blood/golden/session.blood, one line each
mod host;

use std::fmt::Write as _;
use std::io::Write;
use telos_core::{Source, Span};
use telos_ir::{CheckedProgram, Completion, artifact, ast};
use telos_syntax::{ParseOptions, layout, parse_module_with};

fn at(s: Span) -> String {
    format!("{}-{}", s.start, s.end)
}

fn name(i: &ast::Ident) -> String {
    format!("{}@{}", i.name, at(i.span))
}

fn named(i: &ast::Ident, alias: Option<&ast::Ident>) -> String {
    alias.map_or_else(|| name(i), |a| format!("{} as {}", name(i), name(a)))
}

fn tree(source: &Source) -> Vec<u8> {
    let module = match parse_module_with(source, ParseOptions::default()) {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };
    let mut out = String::new();
    for i in &module.imports {
        let public = i.public.map_or_else(String::new, |s| format!("pub@{} ", at(s)));
        let path: Vec<String> = i.path.iter().map(name).collect();
        let _ = write!(out, "{public}import@{} {}", at(i.span), path.join("/"));
        if let Some(a) = &i.alias {
            let _ = write!(out, " as {}", name(a));
        }
        if let Some(items) = &i.items {
            let items: Vec<String> = items.iter().map(|x| named(&x.name, x.alias.as_ref())).collect();
            let _ = write!(out, " {{{}}}", items.join(", "));
        }
        out.push('\n');
    }
    for v in &module.visibility {
        let _ = match v {
            ast::Visibility::Private => write!(out, "private "),
            ast::Visibility::Public { span } => write!(out, "public@{} ", at(*span)),
            ast::Visibility::Opaque { span } => write!(out, "opaque@{} ", at(*span)),
        };
    }
    out.push('\n');
    if let Ok(tokens) = layout::tokens(source) {
        for t in tokens {
            let _ = writeln!(out, "{} {} {} {}", t.role.constructor(), t.breaks, t.adjacent, t.text);
        }
    }
    let program = CheckedProgram::new(module.program, Completion::Checked(Vec::new()));
    let mut bytes = out.into_bytes();
    bytes.extend(artifact::encode(&program).unwrap_or_default());
    bytes
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "run" {
        return host::main(&args[1]);
    }
    let mut out = std::io::stdout().lock();
    for file in args.into_iter().skip(1) {
        let text = std::fs::read_to_string(&file).expect("reads the file");
        let bytes = tree(&Source::new(file, text).expect("small"));
        writeln!(out, "tree {}", bytes.len()).and_then(|()| out.write_all(&bytes)).expect("writes");
    }
}
