//! The Rust reference for blood/conformance/dump.blood: same arguments, same output lines.
use std::io::Write;
use std::path::Path;
use telos_conformance::compare::{Informative, Strictness, compare, compare_plain, show};
use telos_conformance::corpus::{self, CorpusError};
use telos_conformance::format::{Case, CaseError};

fn read(path: &str) -> Result<Case, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("refused\t{e}"))?;
    Case::from_json(&text).map_err(|e| match e {
        CaseError::Json(e) => format!("refused\t{e}"),
        CaseError::Invalid(_) => format!("invalid\t{e}"),
    })
}

fn verdict(path: &str) -> String {
    match read(path) {
        Err(line) => line,
        Ok(case) => format!("accepted\t{}\t{}", serde_json::to_string(&case).expect("serializes"), show(&case)),
    }
}

fn pair(out: &mut Vec<String>, a: &Case, b: &Case, strictness: Strictness) {
    fn both<T: Informative + serde::Serialize + Clone>(out: &mut Vec<String>, at: &str, a: Option<&T>, b: Option<&T>, s: Strictness) {
        if let (Some(a), Some(b)) = (a, b) {
            out.extend(compare(at, a, b, s).iter().map(ToString::to_string));
        }
    }
    both(out, "$.load", Some(&a.load), Some(&b.load), strictness);
    both(out, "$.check", a.check.as_ref(), b.check.as_ref(), strictness);
    for (i, (x, y)) in a.runs.iter().zip(&b.runs).enumerate() {
        both(out, &format!("$.runs[{i}].expect"), Some(&x.expect), Some(&y.expect), strictness);
        for (j, (p, q)) in x.script.iter().flatten().zip(y.script.iter().flatten()).enumerate() {
            both(out, &format!("$.runs[{i}].script[{j}]"), Some(p), Some(q), strictness);
        }
    }
}

fn differences(a: &str, b: &str) -> String {
    let (Ok(a), Ok(b)) = (read(a), read(b)) else { return "refused".to_owned() };
    let mut parts = Vec::new();
    for strictness in [Strictness::Normative, Strictness::Informative] {
        pair(&mut parts, &a, &b, strictness);
        parts.push("--".to_owned());
    }
    parts.extend(compare_plain("$", &a, &b).iter().map(ToString::to_string));
    parts.join("\t")
}

fn corpus(dir: &Path) {
    let files = match corpus::list(dir) {
        Ok(files) => files,
        Err(e) => return println!("{e}"),
    };
    for f in files {
        let shown = match corpus::read(dir, &f) {
            Err(e @ CorpusError::Io { .. }) => e.to_string(),
            Err(_) => "malformed".to_owned(),
            Ok(c) => {
                let modules: Vec<_> = c.modules.iter().map(|(path, s)| format!("{path}={}", s.name())).collect();
                format!("{} {} {}", c.source.name(), c.source.text().len(), modules.join(" "))
            }
        };
        println!("{}\t{}\t{shown}", f.id, f.path.display());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "--corpus" {
        return corpus(Path::new(&args[1]));
    }
    let text = std::fs::read_to_string(&args[1]).expect("list");
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in text.lines().filter(|l| !l.is_empty()) {
        let shown = match line.split_once('\t') {
            Some((a, b)) if args[0] == "--pairs" => differences(a, b),
            _ => verdict(line),
        };
        writeln!(out, "{line}\t{}", shown.replace('\n', "\\n")).expect("writes");
    }
}
