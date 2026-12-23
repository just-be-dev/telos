//! Writes an artifact of a program the checker never saw, to test what the runtime itself
//! refuses at load: `unchecked OUT FILE`.
use telos_ir::{CheckedProgram, Completion};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let text = std::fs::read_to_string(&a[1]).expect("reads");
    let source = telos_core::Source::new("x", text).expect("small");
    let ast = match telos_syntax::parse(&source) { Ok(p) => p, Err(e) => { eprintln!("{}", e.message); std::process::exit(1) } };
    let p = CheckedProgram::new(ast, Completion::Checked(Vec::new()));
    std::fs::write(&a[0], telos_ir::artifact::encode(&p).expect("encodes")).expect("writes");
}
