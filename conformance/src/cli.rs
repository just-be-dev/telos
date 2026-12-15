//! The command line: `telos-conformance [--strict] [--informative] [--quiet]
//! [--cases DIR] [--spec | --both] [--spec-dir DIR] [--extensions] [--feature ID ...]
//! [--positive | --negative] [--list-features] [--json] [ID-PREFIX ...]`.
//!
//! Without `--extensions` it runs the core corpus (`conformance/cases`) exactly as
//! before: **reference mode**, the TypeScript snapshot's expectations. `--spec` runs
//! **spec mode** instead (see [`spec`]): the same cases with the reviewed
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
//! Pending programs with [host checks](crate::host) run them through the host adapter
//! given to [`main_with_host`] (the binary uses [`JournalHost`](crate::JournalHost)):
//! one `pass` / `fail` / `pending` state per documented scenario. A failed scenario
//! fails the run; under `--strict` a selected pending program passes only when all its
//! scenarios pass. An ID prefix selects programs as well as cases, and
//! `<program>#<scenario>` selects scenarios (`durability/replay#D2`). `--json` prints
//! the extension report as one JSON document ([`ExtensionsReport`]) instead of text.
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
//! [`main`] runs no host checks ([`NoHost`]): their scenarios are pending.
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
use crate::host::{self, HostAdapter, HostState, NoHost, ScenarioReport};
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
    /// `--json`: print the extension report as JSON.
    pub json: bool,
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
                         [--list-features] [--json] [ID-PREFIX ...]";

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
                "--json" => o.json = true,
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
        if o.json && !o.extensions {
            return Err(format!("--json applies to the extension corpus only\n{USAGE}"));
        }
        Ok(o)
    }
}

/// Parse `args`, run the corpus against `imp`, print the report, and return the status.
/// Host checks of pending programs stay pending ([`NoHost`]).
pub fn main<P, C, R>(
    imp: Implementation<P, C, R>,
    args: impl IntoIterator<Item = String>,
) -> ExitCode
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    main_with_host(imp, NoHost, args)
}

/// [`main`] with `host` running the [host checks](crate::host) of pending programs.
pub fn main_with_host<P, C, R, H>(
    mut imp: Implementation<P, C, R>,
    mut host: H,
    args: impl IntoIterator<Item = String>,
) -> ExitCode
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
    H: HostAdapter,
{
    let options = match Options::parse(args) {
        Ok(o) => o,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if options.extensions {
        return extensions_main(imp, &mut host, &options);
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

fn extensions_main<P, C, R>(
    mut imp: Implementation<P, C, R>,
    host: &mut dyn HostAdapter,
    options: &Options,
) -> ExitCode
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
    let mut problems = ext.validate(&all);
    problems.extend(host::validate(&ext));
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
    selection.pending.retain(|(_, p)| {
        options.filters.is_empty()
            || options.filters.iter().any(|f| host::filter_selects_program(f, &p.id))
    });
    let cases: Vec<_> = all
        .into_iter()
        .filter(|c| selection.cases.contains(&c.id) && matches_prefix(&options.filters, &c.id))
        .collect();
    let settings = Settings {
        strictness: options.strictness,
        load_locations: LoadLocations::UnpinnedWhenNull,
    };
    let (reports, summary) = run_all_with(&mut imp, &cases, settings);
    let programs: Vec<(String, String)> =
        selection.pending.iter().map(|(f, p)| (f.clone(), p.id.clone())).collect();
    let checks = host::run_checks(&ext, &programs, &options.filters, host);
    let passes = extension_passes(&selection, &summary, &checks, options.policy);
    if options.json {
        let report = ExtensionsReport::new(&ext, &selection, &reports, &summary, &checks, passes);
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("cannot encode the report: {e}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!(
            "{}",
            render_extensions_with_host(
                &ext, &selection, &reports, &summary, &checks, options, passes
            )
        );
    }
    if passes { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Whether an extension run passes: no normative case item and no host scenario fails;
/// under `--strict` also nothing is pending, something was selected, and every
/// selected pending program passes all its host checks.
#[must_use]
pub fn extension_passes(
    selection: &Selection,
    summary: &Summary,
    checks: &[ScenarioReport],
    policy: Policy,
) -> bool {
    let host_failed = checks.iter().any(|c| c.state == HostState::Fail);
    if summary.normative.fail > 0 || host_failed {
        return false;
    }
    match policy {
        Policy::Lenient => true,
        Policy::Strict => {
            summary.normative.pending == 0
                && (summary.cases > 0 || !checks.is_empty())
                && selection
                    .pending
                    .iter()
                    .all(|(_, p)| host::program_state(&p.id, checks) == HostState::Pass)
        }
    }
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
    render_extensions_with_host(ext, selection, reports, summary, &[], options, passes)
}

/// [`render_extensions`] with the host checks of the pending programs: a line per
/// scenario (`host <state> <program>#<scenario>`), a tally, and each program's state.
#[must_use]
pub fn render_extensions_with_host(
    ext: &Extensions,
    selection: &Selection,
    reports: &[CaseReport],
    summary: &Summary,
    checks: &[ScenarioReport],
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
            let checked = if host::check_for(&p.id).is_some() {
                format!(" [host checks: {}]", host::program_state(&p.id, checks).as_str())
            } else {
                String::new()
            };
            let _ = writeln!(out, "  {:13} pending/{}: {}{checked}", p.needs.as_str(), p.id, p.gap);
        }
    }
    if !checks.is_empty() {
        let n = |s: HostState| checks.iter().filter(|c| c.state == s).count();
        let _ = writeln!(
            out,
            "host checks (scenarios of pending programs): {} pass, {} fail, {} pending",
            n(HostState::Pass),
            n(HostState::Fail),
            n(HostState::Pending)
        );
        for c in checks {
            if !options.quiet || c.state == HostState::Fail {
                let _ = writeln!(out, "  host {:7} {}: {}", c.state.as_str(), c.key(), c.detail);
            }
        }
    }
    let host_failed = checks.iter().any(|c| c.state == HostState::Fail);
    let verdict = if passes {
        "PASS"
    } else if summary.normative.fail > 0 {
        "FAIL (normative mismatches)"
    } else if host_failed {
        "FAIL (host checks)"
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

/// `--json`: the extension report as one document, format [`REPORT_FORMAT`].
#[derive(Clone, Debug, serde::Serialize)]
pub struct ExtensionsReport {
    /// [`REPORT_FORMAT`].
    pub format: &'static str,
    /// `pass` or `fail`, as the exit status.
    pub verdict: &'static str,
    /// One entry per selected case.
    pub cases: Vec<CaseState>,
    /// One entry per selected pending program.
    pub pending_programs: Vec<ProgramState>,
    /// One entry per host scenario run (or found pending).
    pub host_checks: Vec<ScenarioReport>,
}

/// The `format` of [`ExtensionsReport`].
pub const REPORT_FORMAT: &str = "telos-conformance-extensions-report/1";

/// A case's state in [`ExtensionsReport`]: `fail` when a normative item failed, else
/// `pending` when one is pending, else `pass`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CaseState {
    /// The case id.
    pub id: String,
    /// Its feature.
    pub feature: String,
    /// `pass`, `fail` or `pending`.
    pub state: HostState,
}

/// A pending program's state in [`ExtensionsReport`].
#[derive(Clone, Debug, serde::Serialize)]
pub struct ProgramState {
    /// The pending id.
    pub id: String,
    /// Its feature.
    pub feature: String,
    /// `host-protocol` or `spec-decision`.
    pub needs: &'static str,
    /// What it waits for.
    pub gap: String,
    /// Whether the catalogue has host checks for it.
    pub host_checked: bool,
    /// [`host::program_state`]: `pending` for a program without host checks.
    pub state: HostState,
}

impl ExtensionsReport {
    /// Assemble the report.
    #[must_use]
    pub fn new(
        ext: &Extensions,
        selection: &Selection,
        reports: &[CaseReport],
        _summary: &Summary,
        checks: &[ScenarioReport],
        passes: bool,
    ) -> Self {
        let cases = reports
            .iter()
            .map(|r| {
                let normative = |f: fn(&Verdict) -> bool| {
                    r.items.iter().any(|i| i.tier == Tier::Normative && f(&i.verdict))
                };
                let state = if normative(|v| matches!(v, Verdict::Fail(_))) {
                    HostState::Fail
                } else if normative(|v| matches!(v, Verdict::Pending(_))) {
                    HostState::Pending
                } else {
                    HostState::Pass
                };
                CaseState {
                    id: r.id.clone(),
                    feature: ext.feature_of(&r.id).unwrap_or_default().to_owned(),
                    state,
                }
            })
            .collect();
        let pending_programs = selection
            .pending
            .iter()
            .map(|(feature, p)| ProgramState {
                id: p.id.clone(),
                feature: feature.clone(),
                needs: p.needs.as_str(),
                gap: p.gap.clone(),
                host_checked: host::check_for(&p.id).is_some(),
                state: host::program_state(&p.id, checks),
            })
            .collect();
        Self {
            format: REPORT_FORMAT,
            verdict: if passes { "pass" } else { "fail" },
            cases,
            pending_programs,
            host_checks: checks.to_vec(),
        }
    }
}
