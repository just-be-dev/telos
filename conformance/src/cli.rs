//! The command line: `telos-conformance [--strict] [--informative] [--quiet]
//! [--cases DIR] [--spec | --both] [--spec-dir DIR] [--extensions] [--feature ID ...]
//! [--positive | --negative] [--list-features] [ID-PREFIX ...]`.
//!
//! Without `--extensions` it runs the core corpus (`conformance/cases`) exactly as
//! before: **reference mode**, the TypeScript snapshot's expectations. `--spec` runs
//! **spec mode** instead (see [`spec`](crate::spec)): the same cases with the reviewed
//! overrides of `conformance/spec/overrides.json` applied, plus the split fixtures of
//! `conformance/spec/cases`; the report ends with the overrides applied and the runs
//! moved or superseded. `--both` runs reference mode, then spec mode, and fails if
//! either fails. `--spec-dir` names another spec directory. `--extensions` (implied by `--feature`, `--positive`, `--negative` and
//! `--list-features`) runs the extension corpus (`conformance/extensions`, see
//! [`extensions`](crate::extensions)): `--cases` then names the extension root, the index
//! is validated against every case before anything runs, `--feature` selects README
//! bullets, expected load failures with `loc: null` accept any location (the kind is
//! still compared, so a syntax error never passes for a semantic rejection), and the
//! selected features' pending programs are listed and counted. Under `--strict` a
//! selection with pending programs fails, since those features cannot be complete.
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
use crate::extensions::{Extensions, Need, Polarity, Selection};
use crate::format::Tier;
use crate::runner::{
    CaseReport, LoadLocations, Policy, Settings, Summary, Tally, Verdict, run_all_with,
};
use crate::spec;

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
    /// `--extensions`: run the extension corpus.
    pub extensions: bool,
    /// `--feature ID`: extension features (README bullets) to select; empty selects all.
    pub features: Vec<String>,
    /// `--positive` / `--negative`: which extension cases of the features to run.
    pub polarity: Polarity,
    /// `--list-features`: print the extension features and exit.
    pub list_features: bool,
    /// `--spec` / `--both`: which expectations the core corpus is judged by.
    pub mode: Mode,
    /// `--spec-dir DIR`: the spec directory (default: [`spec::default_dir`]).
    pub spec_dir: Option<PathBuf>,
}

/// Which expectations the core corpus is judged by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The TypeScript snapshot's expectations, as recorded.
    #[default]
    Reference,
    /// The spec's: reference expectations with the reviewed overrides applied.
    Spec,
    /// Reference mode, then spec mode.
    Both,
}

const USAGE: &str = "usage: telos-conformance [--strict] [--informative] [--quiet] [--cases DIR]
                         [--spec | --both] [--spec-dir DIR]
                         [--extensions] [--feature ID ...] [--positive | --negative]
                         [--list-features] [ID-PREFIX ...]";

impl Options {
    /// Parse arguments (without the program name).
    ///
    /// # Errors
    ///
    /// On an unknown flag, a missing `--cases` or `--feature` value, or both
    /// `--positive` and `--negative`.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut o = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--strict" => o.policy = Policy::Strict,
                "--informative" => o.strictness = Strictness::Informative,
                "--quiet" => o.quiet = true,
                "--extensions" => o.extensions = true,
                "--feature" => {
                    o.features.push(args.next().ok_or("--feature needs a feature id")?);
                    o.extensions = true;
                }
                "--positive" | "--negative" => {
                    let p =
                        if arg == "--positive" { Polarity::Positive } else { Polarity::Negative };
                    if o.polarity != Polarity::Both && o.polarity != p {
                        return Err(format!(
                            "--positive and --negative exclude each other\n{USAGE}"
                        ));
                    }
                    o.polarity = p;
                    o.extensions = true;
                }
                "--list-features" => {
                    o.list_features = true;
                    o.extensions = true;
                }
                "--cases" => {
                    o.cases = Some(args.next().ok_or("--cases needs a directory")?.into());
                }
                "--spec" | "--both" => {
                    let m = if arg == "--spec" { Mode::Spec } else { Mode::Both };
                    if o.mode != Mode::Reference && o.mode != m {
                        return Err(format!("--spec and --both exclude each other\n{USAGE}"));
                    }
                    o.mode = m;
                }
                "--spec-dir" => {
                    o.spec_dir = Some(args.next().ok_or("--spec-dir needs a directory")?.into());
                }
                "-h" | "--help" => return Err(USAGE.to_owned()),
                flag if flag.starts_with('-') => {
                    return Err(format!("unknown flag {flag}\n{USAGE}"));
                }
                _ => o.filters.push(arg),
            }
        }
        if o.extensions && o.mode != Mode::Reference {
            return Err(format!("--spec and --both apply to the core corpus only\n{USAGE}"));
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
    if options.extensions {
        return extensions_main(imp, &options);
    }
    match options.mode {
        Mode::Reference => reference_main(&mut imp, &options),
        Mode::Spec => spec_main(&mut imp, &options),
        Mode::Both => {
            println!("== reference mode (TypeScript snapshot expectations)");
            let reference = reference_main(&mut imp, &options);
            println!("\n== spec mode (reviewed overrides and split fixtures)");
            let spec = spec_main(&mut imp, &options);
            if reference == ExitCode::SUCCESS && spec == ExitCode::SUCCESS {
                ExitCode::SUCCESS
            } else if reference == ExitCode::from(2) || spec == ExitCode::from(2) {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn reference_main<P, C, R>(imp: &mut Implementation<P, C, R>, options: &Options) -> ExitCode
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    let dir = options.cases.clone().unwrap_or_else(corpus::default_dir);
    let (cases, errors) = read_cases(&dir, |id| matches_prefix(&options.filters, id));
    if !errors.is_empty() {
        return malformed(&errors);
    }
    let (reports, summary) = run_all_with(imp, &cases, Settings::from(options.strictness));
    print!("{}", render(&reports, &summary, options));
    if summary.passes(options.policy) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn spec_main<P, C, R>(imp: &mut Implementation<P, C, R>, options: &Options) -> ExitCode
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    let dir = options.cases.clone().unwrap_or_else(corpus::default_dir);
    let spec_dir = options.spec_dir.clone().unwrap_or_else(spec::default_dir);
    let corpus = match spec::open(&dir, &spec_dir) {
        Ok(c) => c.select(&options.filters),
        Err(e) => return malformed(&[e]),
    };
    let (reports, summary) = corpus.run(imp, Settings::from(options.strictness));
    let mut out = render_body(&reports, &summary, options);
    out.push_str(&corpus.render_ledger(!options.quiet));
    let _ = writeln!(out, "{}", verdict(&summary, options.policy));
    print!("{out}");
    if summary.passes(options.policy) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn matches_prefix(filters: &[String], id: &str) -> bool {
    filters.is_empty() || filters.iter().any(|p| id.starts_with(p.as_str()))
}

fn read_cases(
    dir: &std::path::Path,
    keep: impl Fn(&str) -> bool,
) -> (Vec<corpus::LoadedCase>, Vec<CorpusError>) {
    match corpus::list(dir) {
        Err(e) => (Vec::new(), vec![e]),
        Ok(files) => {
            let mut cases = Vec::new();
            let mut errors: Vec<CorpusError> = Vec::new();
            for f in files.iter().filter(|f| keep(&f.id)) {
                match corpus::read(dir, f) {
                    Ok(c) => cases.push(c),
                    Err(e) => errors.push(e),
                }
            }
            (cases, errors)
        }
    }
}

fn malformed(errors: &[CorpusError]) -> ExitCode {
    for e in errors {
        eprintln!("malformed corpus: {e}");
    }
    ExitCode::from(2)
}

fn extensions_main<P, C, R>(mut imp: Implementation<P, C, R>, options: &Options) -> ExitCode
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    let dir = options.cases.clone().unwrap_or_else(crate::extensions::default_dir);
    let ext = match Extensions::open(&dir) {
        Ok(ext) => ext,
        Err(e) => return malformed(&[e]),
    };
    // Validate the index against every case, whatever is selected.
    let (all, errors) = read_cases(&ext.cases_dir(), |_| true);
    if !errors.is_empty() {
        return malformed(&errors);
    }
    let problems = ext.validate(&all);
    if !problems.is_empty() {
        return malformed(&[CorpusError::Extensions { problems }]);
    }
    if options.list_features {
        print!("{}", render_features(&ext));
        return ExitCode::SUCCESS;
    }
    let mut selection = match ext.select(&options.features, options.polarity) {
        Ok(s) => s,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    selection.pending.retain(|(_, p)| matches_prefix(&options.filters, &p.id));
    let cases: Vec<_> = all
        .into_iter()
        .filter(|c| selection.cases.contains(&c.id) && matches_prefix(&options.filters, &c.id))
        .collect();
    let settings = Settings {
        strictness: options.strictness,
        load_locations: LoadLocations::UnpinnedWhenNull,
    };
    let (reports, summary) = run_all_with(&mut imp, &cases, settings);
    // Under --strict a feature with pending programs is not complete.
    let passes = summary.passes(options.policy)
        && (options.policy != Policy::Strict || selection.pending.is_empty());
    print!("{}", render_extensions(&ext, &selection, &reports, &summary, options, passes));
    if passes { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `--list-features`: one line per README bullet with its case counts.
#[must_use]
pub fn render_features(ext: &Extensions) -> String {
    let mut out = String::new();
    let r = &ext.index.readme;
    let _ = writeln!(
        out,
        "features of {} \"{}\" at {} (positive / negative cases, pending programs, spec):",
        r.path, r.section, r.rev
    );
    for b in &ext.index.bullets {
        let _ = writeln!(
            out,
            "  {:32} {:3} / {:3}  pending {:2}  {}",
            b.id,
            b.positive.len(),
            b.negative.len(),
            b.pending.len(),
            b.spec.join(" ")
        );
    }
    out
}

/// The extension report: the core report's case lines and summary, then a tally per
/// feature and the pending programs of the selected features.
#[must_use]
pub fn render_extensions(
    ext: &Extensions,
    selection: &Selection,
    reports: &[CaseReport],
    summary: &Summary,
    options: &Options,
    passes: bool,
) -> String {
    let mut out = render_body(reports, summary, options);
    let _ = writeln!(out, "by feature (items):");
    for b in &ext.index.bullets {
        let mut tally = Tally::default();
        let mut cases = 0;
        for r in reports.iter().filter(|r| ext.feature_of(&r.id) == Some(b.id.as_str())) {
            cases += 1;
            for item in &r.items {
                tally.add(&item.verdict);
            }
        }
        let pending = selection.pending.iter().filter(|(f, _)| f == &b.id).count();
        if cases + pending > 0 {
            let _ = writeln!(
                out,
                "  {:32} {cases:3} cases: {} pass, {} fail, {} pending; {pending} pending programs",
                b.id, tally.pass, tally.fail, tally.pending
            );
        }
    }
    let count = |n: Need| selection.pending.iter().filter(|(_, p)| p.needs == n).count();
    let _ = writeln!(
        out,
        "pending programs (not cases; never pass): {} ({} host-protocol, {} spec-decision)",
        selection.pending.len(),
        count(Need::HostProtocol),
        count(Need::SpecDecision)
    );
    if !options.quiet {
        for (_, p) in &selection.pending {
            let _ = writeln!(out, "  {:13} pending/{}: {}", p.needs.as_str(), p.id, p.gap);
        }
    }
    let verdict = if passes {
        "PASS"
    } else if summary.normative.fail > 0 {
        "FAIL (normative mismatches)"
    } else {
        "FAIL (strict: normative items or pending programs remain, or no case was selected)"
    };
    let _ = writeln!(out, "{verdict}");
    out
}

/// The text report: one line per case, normative failures with their mismatches, legacy
/// divergences in their own section, then the summary.
#[must_use]
pub fn render(reports: &[CaseReport], summary: &Summary, options: &Options) -> String {
    let mut out = render_body(reports, summary, options);
    let _ = writeln!(out, "{}", verdict(summary, options.policy));
    out
}

const fn verdict(summary: &Summary, policy: Policy) -> &'static str {
    match (summary.passes(policy), policy) {
        (true, _) => "PASS",
        (false, Policy::Strict) if summary.normative.fail == 0 => {
            "FAIL (strict: normative items are pending or no case was selected)"
        }
        (false, _) => "FAIL (normative mismatches)",
    }
}

fn render_body(reports: &[CaseReport], summary: &Summary, options: &Options) -> String {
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
    out
}
