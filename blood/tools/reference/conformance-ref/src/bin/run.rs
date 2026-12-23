//! The Rust reference for blood/conformance/run_dump.blood: same arguments, same output.
use std::io::Write;
use std::path::PathBuf;
use telos_conformance::cli::{self, Options};
use telos_conformance::corpus;
use telos_conformance::{
    CheckedLoad, Implementation, LoadLocations, Policy, Settings, Strictness, Summary, SyntaxParser, TelosChecker, TelosRuntime, Verdict, run_case_with,
};

fn main() {
    let mut settings = Settings::default();
    let mut semantics = CheckedLoad::default();
    let mut dir = PathBuf::new();
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--informative" => settings.strictness = Strictness::Informative,
            "--unpinned" => settings.load_locations = LoadLocations::UnpinnedWhenNull,
            "--artifacts" => semantics = CheckedLoad::artifacts(),
            _ => dir = a.into(),
        }
    }
    let mut out = std::io::stdout().lock();
    let mut reports = Vec::new();
    for f in corpus::list(&dir).expect("lists") {
        writeln!(out, "{}", f.id).expect("writes");
        let Ok(case) = corpus::read(&dir, &f) else {
            writeln!(out, "  malformed").expect("writes");
            continue;
        };
        // A new runtime each time: it keeps every execution.
        let mut imp = Implementation { parser: SyntaxParser::new().with_semantics(semantics), checker: TelosChecker, runtime: TelosRuntime::default() };
        let report = run_case_with(&mut imp, &case, settings);
        for i in &report.items {
            write!(out, "  {}\t{}\t", i.subject, i.tier.as_str()).expect("writes");
            match &i.verdict {
                Verdict::Pass => writeln!(out, "pass"),
                Verdict::Pending(p) => writeln!(out, "pending {p}"),
                Verdict::Fail(found) => writeln!(out, "fail").and_then(|()| found.iter().try_for_each(|m| writeln!(out, "    {m}"))),
            }
            .expect("writes");
        }
        reports.push(report);
    }
    let summary = Summary::of(&reports);
    let plain = Options::default();
    let strict = Options { policy: Policy::Strict, quiet: true, ..Options::default() };
    write!(out, "{}{}", cli::render(&reports, &summary, &plain), cli::render(&reports, &summary, &strict)).expect("writes");
}
