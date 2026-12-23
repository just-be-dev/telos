//! The Rust reference for blood/cli/link.blood: links files with telos-modules and writes what the
//! checker would get, so the two linkers can be compared byte for byte.
//!
//!     link-ref FILE...   or   link-ref --list FILE-OF-PATHS
//!
//! For each file: `file PATH`, then `read REASON`, or `rejected N` and N rendered diagnostics, or
//! `linked BYTES` and the linked program in telos-ir's artifact encoding, then `module ID` for each
//! module and `decl LINKED NAME MODULE ROLE VISIBILITY SPELLED...` for each declaration, SPELLED being
//! the linked name as a reader at the start of each source sees it.
use std::io::Write;

use telos_ir::{CheckedProgram, Completion};
use telos_modules::{Declaration, Linked, Role};
use telos_syntax::ast::Visibility;

// The CLI is a binary crate: its module host is used as it stands, by path.
#[path = "../../../../../crates/telos-cli/src/input.rs"]
#[allow(dead_code)]
mod input;
#[path = "../../../../../crates/telos-cli/src/modules.rs"]
#[allow(dead_code)]
mod modules;

use modules::Graph;

fn declaration(linked: &Linked, d: &Declaration, starts: &[u32]) -> String {
    let role = match d.role {
        Role::Entry => "entry",
        Role::Import => "import",
        Role::Builtin => "builtin",
    };
    let visibility = match d.visibility {
        Visibility::Private => "private",
        Visibility::Public { .. } => "public",
        Visibility::Opaque { .. } => "opaque",
    };
    let mut line = format!("decl {} {} {} {role} {visibility}", d.linked, d.name, d.module);
    for at in starts {
        line += &format!(" {}", linked.source_names(&d.linked, Some(*at)));
    }
    line
}

fn main() {
    let mut paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.first().is_some_and(|a| a == "--list") {
        let text = std::fs::read_to_string(&paths[1]).expect("list");
        paths = text.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for path in paths {
        writeln!(out, "file {path}").expect("writes");
        match modules::load(&path, &mut std::io::stdin()) {
            Err(reason) => writeln!(out, "read {reason}").expect("writes"),
            Ok(Graph::Rejected(r)) => {
                writeln!(out, "rejected {}", r.diagnostics.len()).expect("writes");
                for d in &r.diagnostics {
                    writeln!(out, "{}", r.sources.render(d)).expect("writes");
                }
            }
            Ok(Graph::Linked(mut linked)) => {
                let decls = std::mem::take(&mut linked.program.decls);
                let program = telos_syntax::ast::Program { decls };
                let checked = CheckedProgram::new(program, Completion::Checked(Vec::new()));
                let bytes = telos_ir::artifact::encode(&checked).expect("encodes");
                writeln!(out, "linked {}", bytes.len()).expect("writes");
                out.write_all(&bytes).expect("writes");
                writeln!(out).expect("writes");
                for m in &linked.modules {
                    writeln!(out, "module {m}").expect("writes");
                }
                let starts: Vec<u32> = linked.sources.iter().map(|(base, _)| base).collect();
                for d in &linked.declarations {
                    writeln!(out, "{}", declaration(&linked, d, &starts)).expect("writes");
                }
            }
        }
    }
}
