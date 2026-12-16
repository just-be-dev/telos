//! Running a case through an [`Implementation`] and judging each expectation.
//!
//! A case yields one [`Item`] per expectation: its load outcome, its checker report (when
//! it has one), each signature and each run. Each item gets a [`Verdict`]: it passes,
//! fails with [`Mismatch`]es, or is [`Pending`] because the implementation does not do
//! that yet. Items carry their [`Tier`], so callers can keep legacy divergences apart from
//! normative failures (see [`Summary`]).

use telos_core::{Source, Span};

use crate::adapter::{
    CheckReport, Checker, Component, Failed, Implementation, Parser, Pending, Runtime, State, Step,
};
use crate::compare::{Mismatch, Strictness, compare, compare_plain, show};
use crate::corpus::LoadedCase;
use crate::format::{
    CheckExpect, Diagnostic, Exchange, Failure, LoadOutcome, Loc, Outcome, ReuseKind, Run, Tier,
    Value,
};
use crate::loc::loc_of_span;

/// What an item checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// Loading the source.
    Load,
    /// The checker report.
    Check,
    /// The signature of an entry.
    Signature(String),
    /// A run, by index and name.
    Run {
        /// Index in the case's `runs`.
        index: usize,
        /// Its name.
        name: String,
    },
}

impl std::fmt::Display for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load => f.write_str("load"),
            Self::Check => f.write_str("check"),
            Self::Signature(name) => write!(f, "signature {name}"),
            Self::Run { index, name } => write!(f, "run {index} ({name})"),
        }
    }
}

/// How an item came out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Observed what the case expects.
    Pass,
    /// Observed something else.
    Fail(Vec<Mismatch>),
    /// The implementation does not do this yet.
    Pending(Pending),
}

impl Verdict {
    fn from_mismatches(mismatches: Vec<Mismatch>) -> Self {
        if mismatches.is_empty() { Self::Pass } else { Self::Fail(mismatches) }
    }
}

/// One expectation of a case and its verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// What was checked.
    pub subject: Subject,
    /// Its tier.
    pub tier: Tier,
    /// The verdict.
    pub verdict: Verdict,
}

/// Every item of one case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseReport {
    /// The case id.
    pub id: String,
    /// Load, check, signatures, then runs, in case order.
    pub items: Vec<Item>,
}

impl CaseReport {
    /// The run items.
    pub fn runs(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| matches!(i.subject, Subject::Run { .. }))
    }
}

/// How an expected load failure's `loc` is compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoadLocations {
    /// Exactly, `null` included (the core corpus: `null` means "no location").
    #[default]
    Pinned,
    /// An expected `null` means "not pinned yet": any observed location is accepted,
    /// while `kind` is still compared. The extension corpus uses this for static
    /// rejections whose location the spec leaves to the implementation. A syntax failure
    /// never satisfies an expected `runtime` rejection.
    UnpinnedWhenNull,
}

/// Comparison settings for a corpus run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Normative or also informative fields.
    pub strictness: Strictness,
    /// How expected load-failure locations are compared.
    pub load_locations: LoadLocations,
}

impl From<Strictness> for Settings {
    fn from(strictness: Strictness) -> Self {
        Self { strictness, load_locations: LoadLocations::Pinned }
    }
}

/// Run every expectation of `loaded` against `imp`.
pub fn run_case<P, C, R>(
    imp: &mut Implementation<P, C, R>,
    loaded: &LoadedCase,
    strictness: Strictness,
) -> CaseReport
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    run_case_with(imp, loaded, Settings::from(strictness))
}

/// [`run_case`] with explicit [`Settings`].
pub fn run_case_with<P, C, R>(
    imp: &mut Implementation<P, C, R>,
    loaded: &LoadedCase,
    settings: Settings,
) -> CaseReport
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    let Settings { strictness, load_locations } = settings;
    let LoadedCase { id, case, source, modules } = loaded;
    let judge = Judge { source, strictness };
    let mut items = Vec::new();
    let mut item = |subject, tier, verdict| items.push(Item { subject, tier, verdict });

    // Load.
    // A case with `modules` (even none: built-in modules only) is a module graph.
    let graph = case.modules.is_some();
    let loaded_program =
        if graph { imp.parser.load_modules(source, modules) } else { imp.parser.load(source) };
    let program = match loaded_program {
        Err(pending) => {
            item(Subject::Load, case.tier, Verdict::Pending(pending.clone()));
            Err(Blocked::Pending(pending))
        }
        Ok(loaded) => {
            let observed = match &loaded {
                Ok(_) => LoadOutcome::Ok,
                Err(f) => LoadOutcome::Failure(judge.failure(f)),
            };
            let compared = match (&case.load, &observed, load_locations) {
                (
                    LoadOutcome::Failure(Failure { loc: None, .. }),
                    LoadOutcome::Failure(o),
                    LoadLocations::UnpinnedWhenNull,
                ) => LoadOutcome::Failure(Failure { loc: None, ..o.clone() }),
                _ => observed.clone(),
            };
            let mismatches = compare("$.load", &case.load, &compared, strictness);
            item(Subject::Load, case.tier, Verdict::from_mismatches(mismatches));
            loaded.map_err(|_| Blocked::NotLoaded(observed))
        }
    };

    // Check, independent of loading.
    if let Some(expected) = &case.check {
        let report = if graph {
            imp.checker.check_modules(source, modules)
        } else {
            imp.checker.check(source)
        };
        let verdict = match report {
            Err(pending) => Verdict::Pending(pending),
            Ok(report) => Verdict::from_mismatches(compare(
                "$.check",
                expected,
                &judge.check(report),
                strictness,
            )),
        };
        item(Subject::Check, case.tier, verdict);
    }

    // Signatures and runs need the program.
    for (name, expected) in case.signatures.iter().flatten() {
        let verdict = match &program {
            Err(blocked) => blocked.verdict("$.load"),
            Ok(p) => match imp.runtime.signature(p, name) {
                Err(pending) => Verdict::Pending(pending),
                Ok(Err(f)) => Verdict::Fail(vec![Mismatch::new(
                    format!("$.signatures.{name}"),
                    show(expected),
                    show(&Outcome::Failure(judge.failure(&f))),
                )]),
                Ok(Ok(observed)) => Verdict::from_mismatches(compare_plain(
                    &format!("$.signatures.{name}"),
                    expected,
                    &observed,
                )),
            },
        };
        item(Subject::Signature(name.clone()), case.tier, verdict);
    }
    for (index, run) in case.runs.iter().enumerate() {
        let verdict = match &program {
            Err(blocked) => blocked.verdict("$.load"),
            Ok(p) => judge.run(&mut imp.runtime, p, index, run),
        };
        item(Subject::Run { index, name: run.name.clone() }, case.run_tier(run), verdict);
    }
    CaseReport { id: id.clone(), items }
}

/// Why signatures and runs cannot be tried.
enum Blocked {
    Pending(Pending),
    NotLoaded(LoadOutcome),
}

impl Blocked {
    fn verdict(&self, path: &str) -> Verdict {
        match self {
            Self::Pending(p) => Verdict::Pending(p.clone()),
            Self::NotLoaded(observed) => {
                Verdict::Fail(vec![Mismatch::new(path, "\"ok\"", show(observed))])
            }
        }
    }
}

/// Where an execution stands while its script plays.
enum Phase<T> {
    Running(State<T>),
    Cancelled,
    Failed(Failure),
}

struct Judge<'a> {
    source: &'a Source,
    strictness: Strictness,
}

impl Judge<'_> {
    /// The location of `span` in the case's source; `None` for a span of another module
    /// of its graph, which lies past the entry in one span space (§11.5).
    fn loc(&self, span: Span) -> Option<Loc> {
        let len = u32::try_from(self.source.text().len()).unwrap_or(u32::MAX);
        (span.start <= len).then(|| loc_of_span(self.source, span))
    }

    fn failure(&self, f: &Failed) -> Failure {
        Failure { kind: f.kind, loc: f.span.and_then(|s| self.loc(s)), message: f.message.clone() }
    }

    fn check(&self, report: CheckReport) -> CheckExpect {
        CheckExpect {
            status: report.status,
            diagnostics: report
                .diagnostics
                .into_iter()
                .map(|d| Diagnostic {
                    code: d.code,
                    severity: d.severity,
                    loc: d.span.and_then(|s| self.loc(s)),
                    message: d.message,
                })
                .collect(),
            types: report.types,
        }
    }

    fn run<P, R: Runtime<P>>(&self, rt: &mut R, program: &P, index: usize, run: &Run) -> Verdict {
        match self.try_run(rt, program, index, run) {
            Ok(mismatches) => Verdict::from_mismatches(mismatches),
            Err(pending) => Verdict::Pending(pending),
        }
    }

    fn try_run<P, R: Runtime<P>>(
        &self,
        rt: &mut R,
        program: &P,
        index: usize,
        run: &Run,
    ) -> Step<Vec<Mismatch>> {
        let at = format!("$.runs[{index}]");
        let mut mismatches = Vec::new();
        let observed = match run.mode {
            crate::format::Mode::Call => match rt.call(program, &run.entry, &run.args)? {
                Ok(r) => Outcome::Value { value: r.value, display: r.display },
                Err(f) => Outcome::Failure(self.failure(&f)),
            },
            crate::format::Mode::Start => {
                let caps = run.capabilities.as_deref().unwrap_or_default();
                let started = rt.start(program, &run.entry, &run.args, caps)?;
                let mut phase = self.phase(started);
                let mut previous: Option<R::Token> = None;
                for (j, step) in run.script.iter().flatten().enumerate() {
                    let step_at = format!("{at}.script[{j}]");
                    if let Exchange::Reuse { reuse, answer, expect } = step {
                        // Validation guarantees a previous token; a step without one is
                        // reported rather than trusted.
                        let Some(token) = &previous else {
                            mismatches.push(Mismatch::new(step_at, "a consumed token", "none"));
                            break;
                        };
                        let reused = match reuse {
                            ReuseKind::Resume => {
                                let answer = answer.clone().unwrap_or(Value::Unit);
                                rt.resume(program, token, &answer)?.map(|_| ())
                            }
                            ReuseKind::Cancel => rt.cancel(program, token)?,
                        };
                        match reused {
                            Ok(()) => mismatches.push(Mismatch::new(
                                format!("{step_at}.expect"),
                                show(expect),
                                "reusing the token succeeded",
                            )),
                            Err(f) => mismatches.extend(compare(
                                &format!("{step_at}.expect"),
                                expect,
                                &self.failure(&f),
                                self.strictness,
                            )),
                        }
                        continue;
                    }
                    let (Exchange::Resume { request, .. } | Exchange::Cancel { request }) = step
                    else {
                        continue;
                    };
                    let Phase::Running(State::Suspended { request: got, token }) = phase else {
                        mismatches.push(Mismatch::new(
                            format!("{step_at}.request"),
                            show(request),
                            format!(
                                "no request; the execution ended with {}",
                                show(&self.outcome(phase))
                            ),
                        ));
                        return Ok(mismatches);
                    };
                    mismatches.extend(compare_plain(&format!("{step_at}.request"), request, &got));
                    phase = match step {
                        Exchange::Resume { resume, .. } => {
                            self.phase(rt.resume(program, &token, resume)?)
                        }
                        _ => match rt.cancel(program, &token)? {
                            Ok(()) => Phase::Cancelled,
                            Err(f) => Phase::Failed(self.failure(&f)),
                        },
                    };
                    previous = Some(token);
                }
                self.outcome(phase)
            }
        };
        mismatches.extend(compare(
            &format!("{at}.expect"),
            &run.expect,
            &observed,
            self.strictness,
        ));
        Ok(mismatches)
    }

    fn phase<T>(&self, state: Result<State<T>, Failed>) -> Phase<T> {
        match state {
            Ok(s) => Phase::Running(s),
            Err(f) => Phase::Failed(self.failure(&f)),
        }
    }

    fn outcome<T>(&self, phase: Phase<T>) -> Outcome {
        match phase {
            Phase::Running(State::Done(r)) => Outcome::Value { value: r.value, display: r.display },
            Phase::Running(State::Suspended { request, .. }) => Outcome::Pending(request),
            Phase::Cancelled => Outcome::Cancelled,
            Phase::Failed(f) => Outcome::Failure(f),
        }
    }
}

// --- summaries -----------------------------------------------------------------------

/// Counts of verdicts for one tier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// Passed.
    pub pass: usize,
    /// Failed.
    pub fail: usize,
    /// Pending.
    pub pending: usize,
}

impl Tally {
    /// All items counted.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.pass + self.fail + self.pending
    }

    pub(crate) fn add(&mut self, verdict: &Verdict) {
        match verdict {
            Verdict::Pass => self.pass += 1,
            Verdict::Fail(_) => self.fail += 1,
            Verdict::Pending(_) => self.pending += 1,
        }
    }
}

/// How the run of a whole corpus should end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// Fail on normative failures only; pending items are allowed.
    #[default]
    Lenient,
    /// Also fail when any normative item is pending (not covered by the implementation),
    /// or when no case was selected.
    Strict,
}

/// Totals over a set of case reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Cases.
    pub cases: usize,
    /// Run items, normative.
    pub normative_runs: Tally,
    /// Run items, legacy.
    pub legacy_runs: Tally,
    /// All items (load, check, signatures, runs), normative.
    pub normative: Tally,
    /// All items, legacy. A legacy failure is a *divergence*: reported, never fatal.
    pub legacy: Tally,
    /// Pending items by component.
    pub pending_by_component: [usize; 3],
}

impl Summary {
    /// Total the reports.
    #[must_use]
    pub fn of(reports: &[CaseReport]) -> Self {
        let mut s = Self { cases: reports.len(), ..Self::default() };
        for r in reports {
            for item in &r.items {
                let is_run = matches!(item.subject, Subject::Run { .. });
                let (all, runs) = match item.tier {
                    Tier::Normative => (&mut s.normative, &mut s.normative_runs),
                    Tier::Legacy => (&mut s.legacy, &mut s.legacy_runs),
                };
                all.add(&item.verdict);
                if is_run {
                    runs.add(&item.verdict);
                }
                if let Verdict::Pending(p) = &item.verdict {
                    s.pending_by_component[p.component as usize] += 1;
                }
            }
        }
        s
    }

    /// Pending items of `component`.
    #[must_use]
    pub const fn pending(&self, component: Component) -> usize {
        self.pending_by_component[component as usize]
    }

    /// Whether the corpus run succeeds under `policy`.
    #[must_use]
    pub const fn passes(&self, policy: Policy) -> bool {
        match policy {
            Policy::Lenient => self.normative.fail == 0,
            Policy::Strict => {
                self.cases > 0 && self.normative.fail == 0 && self.normative.pending == 0
            }
        }
    }
}

/// Run every case and total the results.
pub fn run_all<P, C, R>(
    imp: &mut Implementation<P, C, R>,
    cases: &[LoadedCase],
    strictness: Strictness,
) -> (Vec<CaseReport>, Summary)
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    run_all_with(imp, cases, Settings::from(strictness))
}

/// [`run_all`] with explicit [`Settings`].
pub fn run_all_with<P, C, R>(
    imp: &mut Implementation<P, C, R>,
    cases: &[LoadedCase],
    settings: Settings,
) -> (Vec<CaseReport>, Summary)
where
    P: Parser,
    C: Checker,
    R: Runtime<P::Program>,
{
    let reports: Vec<CaseReport> = cases.iter().map(|c| run_case_with(imp, c, settings)).collect();
    let summary = Summary::of(&reports);
    (reports, summary)
}
