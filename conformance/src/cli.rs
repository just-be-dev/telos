//! The command line: `telos-conformance [--strict] [--informative] [--quiet]
//! [--cases DIR] [ID-PREFIX ...]`.
//!
//! An implementation crate can reuse it with its own adapter:
//!
//! ```no_run
//! use telos_conformance::{Implementation, cli};
//! fn main() -> std::process::ExitCode {
//!     cli::main(Implementation::pending(), std::env::args().skip(1))
//! }
//! ```
//!
//! Exit status: 0 when the corpus passes under the policy, 1 when it does not, 2 for
//! bad arguments or a malformed corpus.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::adapter::{Checker, Component, Implementation, Parser, Runtime};
use crate::compare::Strictness;
use crate::corpus::{self, CorpusError};
use crate::format::Tier;
use crate::runner::{CaseReport, Policy, Summary, Tally, Verdict, run_all};

/// Parsed command-line options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// The corpus directory (default: [`corpus::default_dir`]).
    pub cases: Option<PathBuf>,
    /// `--strict`: pending normative items fail the run.
    pub policy: Policy,
    /// `--informative`: also compare messages, displays and types the cases record.
    pub strictness: Strictness,
    /// `--quiet`: print only failures, divergences and the summary.
    pub quiet: bool,
    /// Case id prefixes; empty selects every case.
    pub filters: Vec<String>,
}

const USAGE: &str =
    "usage: telos-conformance [--strict] [--informative] [--quiet] [--cases DIR] [ID-PREFIX ...]";

impl Options {
    /// Parse arguments (without the program name).
    ///
    /// # Errors
    ///
    /// On an unknown flag or a missing `--cases` value.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut o = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--strict" => o.policy = Policy::Strict,
                "--informative" => o.strictness = Strictness::Informative,
                "--quiet" => o.quiet = true,
                "--cases" => {
                    o.cases = Some(args.next().ok_or("--cases needs a directory")?.into());
                }
                "-h" | "--help" => return Err(USAGE.to_owned()),
                flag if flag.starts_with('-') => {
                    return Err(format!("unknown flag {flag}\n{USAGE}"));
                }
                _ => o.filters.push(arg),
            }
        }
        Ok(o)
    }
}

/// Parse `args`, run the corpus against `imp`, print the report, and return the status.
pub fn main<P, C, R>(
    mut imp: Implementation<P, C, R>,
    args: impl IntoIterator<Item = String>,
) -> ExitCode
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    let options = match Options::parse(args) {
        Ok(o) => o,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let dir = options.cases.clone().unwrap_or_else(corpus::default_dir);
    let (cases, errors) = match corpus::list(&dir) {
        Err(e) => (Vec::new(), vec![e]),
        Ok(files) => {
            let mut cases = Vec::new();
            let mut errors: Vec<CorpusError> = Vec::new();
            for f in files.iter().filter(|f| {
                options.filters.is_empty()
                    || options.filters.iter().any(|p| f.id.starts_with(p.as_str()))
            }) {
                match corpus::read(&dir, f) {
                    Ok(c) => cases.push(c),
                    Err(e) => errors.push(e),
                }
            }
            (cases, errors)
        }
    };
    if !errors.is_empty() {
        for e in &errors {
            eprintln!("malformed corpus: {e}");
        }
        return ExitCode::from(2);
    }
    let (reports, summary) = run_all(&mut imp, &cases, options.strictness);
    print!("{}", render(&reports, &summary, &options));
    if summary.passes(options.policy) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The text report: one line per case, normative failures with their mismatches, legacy
/// divergences in their own section, then the summary.
#[must_use]
pub fn render(reports: &[CaseReport], summary: &Summary, options: &Options) -> String {
    let mut out = String::new();
    let mut divergences = String::new();
    for r in reports {
        let normative_fail = r
            .items
            .iter()
            .any(|i| i.tier == Tier::Normative && matches!(i.verdict, Verdict::Fail(_)));
        let pending = r.items.iter().any(|i| matches!(i.verdict, Verdict::Pending(_)));
        let tag = if normative_fail {
            "FAIL"
        } else if pending {
            "pend"
        } else {
            "ok  "
        };
        if !options.quiet || normative_fail {
            let _ = writeln!(out, "{tag} {}", r.id);
        }
        for item in &r.items {
            match (&item.verdict, item.tier) {
                (Verdict::Fail(ms), Tier::Normative) => {
                    let _ = writeln!(out, "     {}:", item.subject);
                    for m in ms {
                        let _ = writeln!(out, "       {m}");
                    }
                }
                (Verdict::Fail(ms), Tier::Legacy) => {
                    let _ = writeln!(divergences, "  {} / {}:", r.id, item.subject);
                    for m in ms {
                        let _ = writeln!(divergences, "       {m}");
                    }
                }
                (Verdict::Pending(p), _) if !options.quiet => {
                    let _ =
                        writeln!(out, "     pending {} {}: {p}", item.tier.as_str(), item.subject);
                }
                _ => {}
            }
        }
    }
    if !divergences.is_empty() {
        let _ =
            writeln!(out, "\nlegacy divergences (allowed; see each case's quirk):\n{divergences}");
    }
    let tally = |t: &Tally| format!("{} pass, {} fail, {} pending", t.pass, t.fail, t.pending);
    let _ = writeln!(out, "\n{} cases", summary.cases);
    let _ = writeln!(
        out,
        "runs:      normative {} | legacy {}",
        tally(&summary.normative_runs),
        tally(&summary.legacy_runs)
    );
    let _ = writeln!(
        out,
        "all items: normative {} | legacy {}",
        tally(&summary.normative),
        tally(&summary.legacy)
    );
    let _ = writeln!(
        out,
        "pending by component: parser {}, checker {}, runtime {}",
        summary.pending(Component::Parser),
        summary.pending(Component::Checker),
        summary.pending(Component::Runtime),
    );
    let verdict = match (summary.passes(options.policy), options.policy) {
        (true, _) => "PASS",
        (false, Policy::Strict) if summary.normative.fail == 0 => {
            "FAIL (strict: normative items are pending or no case was selected)"
        }
        (false, _) => "FAIL (normative mismatches)",
    };
    let _ = writeln!(out, "{verdict}");
    out
}
