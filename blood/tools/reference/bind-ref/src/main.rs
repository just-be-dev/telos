//! `bind-ref FILE`: what telos-bindgen makes of host contracts, for tools/parity_bind.py; bind/lines.blood is the same
//! program over the port. Each line of FILE is a JSON object: `contract` (the document's text) with `target` and
//! `options` (pairs) to generate bindings, or with `found` to compare two documents. Each answer follows a line
//! `case N`.

use telos_bindgen::{Contract, Generator, Input, Options, Outline, Program, compat, generate};
use telos_bindgen_typescript::{EffectTs, TypeScript};

fn bindings(case: &serde_json::Value) -> Result<String, String> {
    let contract = Contract::parse(case["contract"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
    let text = |v: &serde_json::Value| v.as_str().unwrap_or("").to_owned();
    let options = Options::new(case["options"].as_array().into_iter().flatten().map(|o| (text(&o[0]), text(&o[1]))));
    let target: &dyn Generator = match case["target"].as_str() {
        Some("outline") => &Outline,
        Some("typescript") => &TypeScript,
        _ => &EffectTs,
    };
    let input = Input { contract: &contract, program: &Program::default(), options: &options };
    let made = generate(target, &input).map_err(|e| e.to_string())?;
    Ok(made.files().iter().map(|f| format!("{}\n{}", f.path, f.contents)).collect())
}

fn main() {
    let path = std::env::args().nth(1).expect("a FILE");
    let cases = std::fs::read_to_string(path).expect("a readable FILE");
    let mut out = String::new();
    for (i, line) in cases.lines().enumerate() {
        let case: serde_json::Value = serde_json::from_str(line).expect("a case");
        let answer = match case["found"].as_str() {
            Some(found) => compat::differences(case["contract"].as_str().unwrap_or(""), found).map(|d| d.join("\n")),
            None => bindings(&case),
        };
        out.push_str(&format!("case {i}\n{}\n", answer.unwrap_or_else(|e| format!("error: {e}"))));
    }
    print!("{out}");
}
