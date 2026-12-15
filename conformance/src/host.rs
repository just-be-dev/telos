//! Host checks: executable scenarios for the extension corpus's pending programs.
//!
//! A pending program (`extensions/pending/<id>.telos`) is not a case because
//! `telos-conformance/1` cannot express its host side: journals, worker loss, replay,
//! forced collection, cleanup after a cancel. Its header comment documents what a
//! conforming host must observe. The [`catalogue`] turns each documented expectation into
//! a named [`Scenario`] of that program; a [`HostAdapter`] runs the scenario against the
//! program's source (read from the corpus, never copied) and reports a [`HostState`].
//!
//! The catalogue is portable data: ids, spec references, the expectation and the
//! [`Hook`]s it needs. The adapter is the implementation's: the Rust one is
//! [`JournalHost`](crate::JournalHost) (`telos-journal` on the checked `telos` façade);
//! [`NoHost`] leaves every scenario pending. A scenario whose hooks the adapter does not
//! [`supports`](HostAdapter::supports) is pending without running, so a hook added
//! later (cleanup requests after a cancel, task identity) turns
//! pending scenarios into executed ones without touching the runner.
//!
//! A pending program counts as covered only when every one of its scenarios passes;
//! programs without catalogue entries stay pending exactly as before.

use std::collections::BTreeSet;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::extensions::{Extensions, Need};

/// A host capability beyond starting, answering, cancelling and recovering a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hook {
    /// A journal: start, answer, dispatch markers, cancellation, worker loss, recovery
    /// and verification of a run (§10.1–10.5).
    Journal,
    /// A control that collects at every safe point of a run, or never (§12.2, audit
    /// D8); in Rust, `telos::Limits::collection`.
    ForcedCollection,
    /// Requests issued by cleanup code after the host cancels a pending operation
    /// (§10.4, §13; `pending/cleanup/cancel-while-suspended`).
    CleanupRequests,
    /// Cancelling while a release waits on the host: the cancellation is masked until
    /// the release completes (§9.1, audit R9; `pending/cleanup/masked-release`).
    MaskedCancel,
    /// An exit report with secondary causes besides the primary outcome (§9.1, §13.4,
    /// audit R8; `pending/cleanup/release-failure`).
    ExitReport,
    /// Several outstanding requests with task identity (§9; `pending/concurrency/*`).
    TaskIdentity,
    /// A host execution-limit outcome (frame or heap limit), distinct from a value, an
    /// expected failure and a crash, with configurable limits (§2.5 Budgets, §10,
    /// audit C16; `pending/control/recursion-limit`).
    LimitOutcome,
    /// Real files below a granted directory answering the `File` capability of
    /// `File.open` (audit R11; `pending/cleanup/file-open`).
    FileSystem,
    /// The runtime discharges an entry's trusted `Heap` requirement: the host grants
    /// nothing for it, cannot grant it as a capability, and the entry runs with no
    /// host capabilities (§5.1, §5.2; `pending/ownership/heap-counter-aliases`).
    HeapDischarge,
}

impl Hook {
    /// The kebab-case name used in reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Journal => "journal",
            Self::ForcedCollection => "forced-collection",
            Self::CleanupRequests => "cleanup-requests",
            Self::MaskedCancel => "masked-cancel",
            Self::ExitReport => "exit-report",
            Self::TaskIdentity => "task-identity",
            Self::LimitOutcome => "limit-outcome",
            Self::FileSystem => "file-system",
            Self::HeapDischarge => "heap-discharge",
        }
    }
}

/// One documented expectation of a pending program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Scenario {
    /// Unique within its program, e.g. `D2`. Selected as `<program>#<id>`.
    pub id: &'static str,
    /// Spec sections and audit rows it rests on.
    pub spec: &'static str,
    /// The expected outcome, from the program's header comment or the cited row.
    pub expect: &'static str,
    /// Hooks the scenario needs besides running the program.
    pub needs: &'static [Hook],
}

/// The scenarios of one pending program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HostCheck {
    /// The pending id (path below `pending/` without `.telos`).
    pub program: &'static str,
    /// Its scenarios.
    pub scenarios: &'static [Scenario],
}

const JOURNAL: &[Hook] = &[Hook::Journal];

/// Every host check, by pending program. Each scenario restates one expectation of the
/// program's header comment (or the spec row it cites); none is inferred from an
/// implementation.
#[must_use]
pub const fn catalogue() -> &'static [HostCheck] {
    &[
        HostCheck {
            program: "durability/replay",
            scenarios: &[
                Scenario {
                    id: "D1",
                    spec: "§12.2 \"Run once in memory and once with journaled replies\", audit D1",
                    expect: "the in-memory façade and two journaled runs make the same requests in \
                             the same order and return the same result; the journals are identical",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "D2",
                    spec: "§10.1–10.3, §12.1 row 1, audit D2",
                    expect: "after the worker is lost at Approval.Wait, replay dispatches no second \
                             Model.Draft and suspends at the same Approval.Wait with the same op_id \
                             (run, task path, sequence), appending nothing",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "D3",
                    spec: "§10.3 item 1, audit D3",
                    expect: "requests get distinct op_ids, also when one source line issues several \
                             (the loop line of durability/collection-independence); re-execution \
                             reproduces them",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "D4",
                    spec: "§10.3 item 5, §12.1 row 7, audit D4",
                    expect: "replaying against a changed program or a changed request argument stops \
                             with a mismatch before dispatching or appending",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "D5",
                    spec: "§12.1 row 6, audit D5",
                    expect: "a journal round-trip of Ok(Err(ModelError(\"x\"))) keeps both layers and \
                             the nominal identity; a run failing with ModelError(\"x\") recovers \
                             and verifies to the same outcome",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "command-in-doubt",
                    spec: "§10.3 table, §12.1 row 3",
                    expect: "a Reports.Publish command dispatched before worker loss recovers \
                             under its original op_id as maybe-delivered (never as a fresh \
                             request); one not dispatched recovers as not started; recovery \
                             dispatches nothing and only one outcome commits",
                    needs: JOURNAL,
                },
            ],
        },
        HostCheck {
            program: "durability/worker-loss",
            scenarios: &[
                Scenario {
                    id: "no-cleanup-on-loss",
                    spec: "§10.4 (Proposed host profile), audit D7",
                    expect: "the worker lost while suspended on Log.Ev(\"use\") emits no release; a \
                             recovering worker finds the same Log.Ev(\"use\") pending",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "recover-completes",
                    spec: "§10.4 (Proposed host profile), audit D7",
                    expect: "a recovering worker that completes the run emits the release exactly once",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "recover-cancels",
                    spec: "§10.4 (Proposed host profile), audit D7",
                    expect: "a recovering worker that cancels the run later emits the release exactly \
                             once, as a request issued by cleanup after the cancel",
                    needs: &[Hook::Journal, Hook::CleanupRequests],
                },
            ],
        },
        HostCheck {
            program: "cleanup/cancel-while-suspended",
            scenarios: &[
                Scenario {
                    id: "release-after-cancel",
                    spec: "§7.1, §10 \"Cancel\", audit R5, 12a, 12.3",
                    expect: "cancelling while the body waits on Log.Ev(\"use\") issues Log.Ev(\"rel\") \
                             once as a request after the cancel; answering it ends the run \
                             cancelled; reusing the cancelled token fails",
                    needs: &[Hook::CleanupRequests],
                },
                Scenario {
                    id: "journaled",
                    spec: "§10.3, §10.4, audit R5",
                    expect: "journaled, the cancel commits before the release request; a worker lost \
                             while the release waits recovers at the same Log.Ev(\"rel\") without \
                             re-running the body; the run ends cancelled with one release and \
                             verifies",
                    needs: &[Hook::Journal, Hook::CleanupRequests],
                },
            ],
        },
        HostCheck {
            program: "cleanup/masked-release",
            scenarios: &[Scenario {
                id: "masked",
                spec: "§9.1, audit R9",
                expect: "a cancel while the release waits on Log.Ev(\"rel\") leaves that request \
                             pending; once answered the release has run once and the run ends \
                             cancelled, in memory and journaled (with verification)",
                needs: &[Hook::Journal, Hook::CleanupRequests, Hook::MaskedCancel],
            }],
        },
        HostCheck {
            program: "cleanup/release-failure",
            scenarios: &[Scenario {
                id: "secondary-cause",
                spec: "§9.1, §13.4, audit R8",
                expect: "main's primary failure is First; Second is kept as a secondary cause of \
                         the exit report",
                needs: &[Hook::ExitReport],
            }],
        },
        HostCheck {
            program: "cleanup/file-open",
            scenarios: &[
                Scenario {
                    id: "writes-and-closes",
                    spec: "§4.2, §6.2, audit R11, P4",
                    expect: "with dashboard.log in the granted directory: the file opens, both \
                             writes happen, it closes exactly once after the body and before \
                             file_logger returns; the file holds the writes",
                    needs: &[Hook::FileSystem],
                },
                Scenario {
                    id: "open-fails",
                    spec: "§4.2, §6.2, audit R11",
                    expect: "without dashboard.log: opening fails with FileNotFound, the body is \
                             skipped (no write, no close) and main returns the Err",
                    needs: &[Hook::FileSystem],
                },
                Scenario {
                    id: "outside-grant",
                    spec: "§4.2, audit R11",
                    expect: "a path outside the granted directory (../, absolute) is \
                             PermissionDenied without touching the file; the body is skipped",
                    needs: &[Hook::FileSystem],
                },
                Scenario {
                    id: "cancel-closes",
                    spec: "§7.1, §10 \"Cancel\", audit R5, R11, P4",
                    expect: "cancelling at the first write closes the file exactly once (a request \
                             issued by cleanup after the cancel), then the run ends cancelled \
                             with no handle open",
                    needs: &[Hook::FileSystem, Hook::CleanupRequests],
                },
                Scenario {
                    id: "journaled",
                    spec: "§10.1–10.3, §12.2, audit R11",
                    expect: "a journaled run makes the in-memory requests and result and verifies \
                             without touching the file again",
                    needs: &[Hook::FileSystem, Hook::Journal],
                },
            ],
        },
        HostCheck {
            program: "concurrency/scheduling-order",
            scenarios: &[
                Scenario {
                    id: "fork-order",
                    spec: "§9.3 (Proposed reference scheduler)",
                    expect: "both children are suspended at once: Log.Ev(\"a\") from task 0.0 then \
                             Log.Ev(\"b\") from task 0.1, in fork order, under distinct tokens",
                    needs: &[Hook::TaskIdentity],
                },
                Scenario {
                    id: "any-answer-order",
                    spec: "§9.3 (Proposed reference scheduler)",
                    expect: "answering in fork order or in reverse order both yield ((), ())",
                    needs: &[Hook::TaskIdentity],
                },
                Scenario {
                    id: "journaled",
                    spec: "§9.3, §10.1–10.4 (Proposed)",
                    expect: "journaled, both requests are pending at once as run/0.0/0 and \
                             run/0.1/0; answered in either order the run returns ((), ()) and its \
                             journal verifies; a worker lost after one answer recovers the other \
                             request without appending or re-asking, and a duplicate answer is \
                             refused",
                    needs: &[Hook::TaskIdentity, Hook::Journal],
                },
            ],
        },
        HostCheck {
            program: "control/recursion-limit",
            scenarios: &[
                Scenario {
                    id: "limit-outcome",
                    spec: "§2.5 Budgets, §10, audit C16",
                    expect: "main ends with a host execution-limit outcome (not a value, a \
                             catchable Err or a crash), under the default limits and a lowered \
                             frame limit",
                    needs: &[Hook::LimitOutcome],
                },
                Scenario {
                    id: "limit-releases",
                    spec: "§2.5 Budgets, audit C16, P4",
                    expect: "guarded asks Log.Ev(\"acq\"), then Log.Ev(\"rel\") once, then ends \
                             with the limit outcome, in memory and journaled (with verification)",
                    needs: &[Hook::LimitOutcome, Hook::CleanupRequests, Hook::Journal],
                },
            ],
        },
        HostCheck {
            program: "concurrency/fail-fast",
            scenarios: &[
                Scenario {
                    id: "runtime-cancel",
                    spec: "§9 rule 4, §9.1, audit R12",
                    expect: "b's Log.Ev(\"b\") is withdrawn by the runtime (the host cancels nothing); \
                         main returns Err(Boom); the withdrawn token is refused afterwards",
                    needs: &[Hook::TaskIdentity],
                },
                Scenario {
                    id: "journaled",
                    spec: "§9 rule 4, §10.1–10.3",
                    expect: "journaled, b's request and its withdrawal are committed before the \
                         outcome Err(Boom); an answer to b is refused as stale; verification \
                         replays the same records",
                    needs: &[Hook::TaskIdentity, Hook::Journal],
                },
            ],
        },
        HostCheck {
            program: "concurrency/selective-waiting",
            scenarios: &[
                Scenario {
                    id: "receive-wins",
                    spec: "§9.5, 12.24 (provisional host provider)",
                    expect: "Wait.Receive(\"inbox\") then Wait.Sleep(5) are outstanding from task 0 \
                             in list order; answering the receive returns Received(..), withdraws \
                             the timer, and the timer's token is refused afterwards",
                    needs: &[Hook::TaskIdentity],
                },
                Scenario {
                    id: "timer-wins",
                    spec: "§9.5, 12.24 (provisional host provider)",
                    expect: "answering the timer returns TimedOut and withdraws the receive, so \
                             no message is consumed: the receive's token is refused afterwards",
                    needs: &[Hook::TaskIdentity],
                },
                Scenario {
                    id: "ready-together",
                    spec: "§9.5.2 rule 2 (provisional host provider)",
                    expect: "the timer and a message delivered in one check (timer listed first) \
                             resolve in depth-first list order: Received(..) wins, the timer is \
                             withdrawn and refused",
                    needs: &[Hook::TaskIdentity],
                },
                Scenario {
                    id: "journaled",
                    spec: "§9.5, §10.1–10.4 (provisional host provider)",
                    expect: "journaled, a worker lost inside the choice recovers both leaves \
                             without appending; answers delivered together commit one batch \
                             naming the receive as winner, then the timer's withdrawal; the run \
                             returns Received(..), the timer's late answer is stale, and \
                             verification delivers the same batch to the same winner",
                    needs: &[Hook::TaskIdentity, Hook::Journal],
                },
            ],
        },
        HostCheck {
            program: "durability/collection-independence",
            scenarios: &[
                Scenario {
                    id: "baseline",
                    spec: "§12.2, audit D8",
                    expect: "without forced collection, the in-memory façade, two journaled runs and \
                             their verification log a, b, c in order and return 3",
                    needs: JOURNAL,
                },
                Scenario {
                    id: "forced-collection",
                    spec: "§12.2, audit D8",
                    expect: "collecting at every safe point gives the same request trace and result \
                             as no collection",
                    needs: &[Hook::Journal, Hook::ForcedCollection],
                },
            ],
        },
        HostCheck {
            program: "ownership/heap-counter-aliases",
            scenarios: &[
                Scenario {
                    id: "discharged",
                    spec: "§5.1, §5.2, 12a \"Invoke the counter aliases in §5.2\"",
                    expect: "main and counter advertise no host requirement (Heap is the \
                             runtime's); main runs with no capabilities and returns (1, 2, 1); \
                             a host that offers Heap as a capability is refused",
                    needs: &[Hook::HeapDischarge],
                },
                Scenario {
                    id: "collected-and-journaled",
                    spec: "§5.2, §10.1–10.3, §12.2",
                    expect: "collecting at every safe point, and a journaled run with no \
                             bindings (and its verification), also return (1, 2, 1): the \
                             aliased cell survives collection and no Heap operation reaches \
                             the journal",
                    needs: &[Hook::HeapDischarge, Hook::ForcedCollection, Hook::Journal],
                },
            ],
        },
    ]
}

/// The catalogue entry of a pending program.
#[must_use]
pub fn check_for(program: &str) -> Option<&'static HostCheck> {
    catalogue().iter().find(|c| c.program == program)
}

/// The state of a scenario or a program, machine-readable as `pass`, `fail`, `pending`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostState {
    /// Ran; every expectation held.
    Pass,
    /// Ran, or tried to: an expectation failed (including a source that does not load).
    Fail,
    /// Not run: the adapter lacks a hook the scenario needs, or has no host checks.
    Pending,
}

impl HostState {
    /// `pass`, `fail` or `pending`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Pending => "pending",
        }
    }
}

/// What a scenario observed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observed {
    /// The verdict.
    pub state: HostState,
    /// Evidence on a pass, the first broken expectation on a failure, the missing
    /// hook or protocol when pending.
    pub detail: String,
}

impl Observed {
    /// A pass with its evidence.
    #[must_use]
    pub fn pass(detail: impl Into<String>) -> Self {
        Self { state: HostState::Pass, detail: detail.into() }
    }

    /// A failure.
    #[must_use]
    pub fn fail(detail: impl Into<String>) -> Self {
        Self { state: HostState::Fail, detail: detail.into() }
    }

    /// Not run.
    #[must_use]
    pub fn pending(detail: impl Into<String>) -> Self {
        Self { state: HostState::Pending, detail: detail.into() }
    }
}

impl From<Result<String, String>> for Observed {
    fn from(r: Result<String, String>) -> Self {
        r.map_or_else(Self::fail, Self::pass)
    }
}

/// What a scenario runs against.
#[derive(Clone, Debug)]
pub struct ScenarioInput<'a> {
    /// The pending program's id.
    pub program: &'a str,
    /// Its source text, as in the corpus.
    pub source: &'a str,
    /// The scenario.
    pub scenario: &'a Scenario,
    /// The corpus's `pending/` directory, for scenarios that also run a sibling program.
    pub pending_dir: &'a Path,
}

impl ScenarioInput<'_> {
    /// The source of another pending program.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn pending_source(&self, id: &str) -> Result<String, String> {
        read_pending(self.pending_dir, id)
    }
}

/// An implementation's host side.
pub trait HostAdapter {
    /// Whether the adapter provides `hook`.
    fn supports(&self, hook: Hook) -> bool;

    /// Run `input.scenario`. Only called when every hook it needs is supported. An
    /// unknown scenario should be reported [`HostState::Pending`].
    fn run(&mut self, input: &ScenarioInput<'_>) -> Observed;
}

/// No host side: every scenario is pending.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoHost;

impl HostAdapter for NoHost {
    fn supports(&self, _: Hook) -> bool {
        false
    }

    fn run(&mut self, _: &ScenarioInput<'_>) -> Observed {
        Observed::pending("no host adapter")
    }
}

/// One scenario's result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScenarioReport {
    /// The pending program.
    pub program: String,
    /// The scenario id.
    pub scenario: String,
    /// The feature (README bullet) the program is listed under.
    pub feature: String,
    /// The spec reference.
    pub spec: String,
    /// The expectation.
    pub expect: String,
    /// The verdict.
    pub state: HostState,
    /// See [`Observed::detail`].
    pub detail: String,
}

impl ScenarioReport {
    /// `<program>#<scenario>`.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}#{}", self.program, self.scenario)
    }
}

/// Whether a filter (an id prefix, or `<program>#<scenario-prefix>`) selects `program`.
#[must_use]
pub fn filter_selects_program(filter: &str, program: &str) -> bool {
    match filter.split_once('#') {
        Some((p, _)) => p == program,
        None => program.starts_with(filter),
    }
}

fn filter_selects_scenario(filters: &[String], program: &str, scenario: &str) -> bool {
    filters.is_empty()
        || filters.iter().any(|f| match f.split_once('#') {
            Some((p, s)) => p == program && scenario.starts_with(s),
            None => program.starts_with(f.as_str()),
        })
}

/// Run the scenarios of `programs` (pending ids with their feature) selected by
/// `filters` (empty: all) against `host`. Programs without catalogue entries produce
/// nothing. A panicking scenario fails.
pub fn run_checks(
    ext: &Extensions,
    programs: &[(String, String)],
    filters: &[String],
    host: &mut dyn HostAdapter,
) -> Vec<ScenarioReport> {
    let pending_dir = ext.dir.join("pending");
    let mut out = Vec::new();
    for (feature, program) in programs {
        let Some(check) = check_for(program) else { continue };
        let source = read_pending(&pending_dir, program);
        for scenario in
            check.scenarios.iter().filter(|s| filter_selects_scenario(filters, program, s.id))
        {
            let missing: Vec<&str> =
                scenario.needs.iter().filter(|h| !host.supports(**h)).map(|h| h.as_str()).collect();
            let observed = if !missing.is_empty() {
                Observed::pending(format!("host lacks hook {}", missing.join(", ")))
            } else {
                match &source {
                    Err(e) => Observed::fail(e.clone()),
                    Ok(source) => {
                        let input =
                            ScenarioInput { program, source, scenario, pending_dir: &pending_dir };
                        catch_unwind(AssertUnwindSafe(|| host.run(&input))).unwrap_or_else(|p| {
                            let what = p
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                                .unwrap_or_default();
                            Observed::fail(format!("the scenario panicked: {what}"))
                        })
                    }
                }
            };
            out.push(ScenarioReport {
                program: program.clone(),
                scenario: scenario.id.to_owned(),
                feature: feature.clone(),
                spec: scenario.spec.to_owned(),
                expect: scenario.expect.to_owned(),
                state: observed.state,
                detail: observed.detail,
            });
        }
    }
    out
}

/// The state of `program` given the scenario reports: `fail` if any scenario failed,
/// else `pending` if any is pending or none ran (including programs without host
/// checks), else `pass`.
#[must_use]
pub fn program_state(program: &str, reports: &[ScenarioReport]) -> HostState {
    let states: BTreeSet<HostState> =
        reports.iter().filter(|r| r.program == program).map(|r| r.state).collect();
    if states.contains(&HostState::Fail) {
        HostState::Fail
    } else if states.is_empty() || states.contains(&HostState::Pending) {
        HostState::Pending
    } else {
        HostState::Pass
    }
}

/// Problems with the catalogue against the extension index: a program the index lists
/// must be a `host-protocol` pending program with a source file; scenario ids are
/// unique and non-empty. Programs the index does not list are skipped (see
/// [`unlisted`]). Empty when consistent.
#[must_use]
pub fn validate(ext: &Extensions) -> Vec<String> {
    let mut out = Vec::new();
    let mut programs = BTreeSet::new();
    for check in catalogue() {
        if !programs.insert(check.program) {
            out.push(format!("host: {} has two catalogue entries", check.program));
        }
        let listed =
            ext.index.bullets.iter().flat_map(|b| &b.pending).find(|p| p.id == check.program);
        // Another extension root (`--cases DIR`) need not list every program.
        if let Some(p) = listed {
            if p.needs != Need::HostProtocol {
                out.push(format!("host: {} needs {}, not a host protocol", check.program, p.needs));
            }
            if ext.pending_files.binary_search(&check.program.to_owned()).is_err() {
                out.push(format!("host: missing pending/{}.telos", check.program));
            }
        }
        if check.scenarios.is_empty() {
            out.push(format!("host: {} has no scenarios", check.program));
        }
        let mut ids = BTreeSet::new();
        for s in check.scenarios {
            if s.id.is_empty() || s.id.contains('#') || !ids.insert(s.id) {
                out.push(format!(
                    "host: {} has a bad or repeated scenario id {:?}",
                    check.program, s.id
                ));
            }
        }
    }
    out
}

fn read_pending(dir: &Path, id: &str) -> Result<String, String> {
    let path: PathBuf = dir.join(format!("{id}.telos"));
    fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Catalogue programs that `ext`'s index does not list (none for the shipped corpus).
#[must_use]
pub fn unlisted(ext: &Extensions) -> Vec<&'static str> {
    catalogue().iter().map(|c| c.program).filter(|id| ext.feature_of(id).is_none()).collect()
}
