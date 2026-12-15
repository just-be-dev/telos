//! Host checks: the pending durability programs run on `telos-journal`.
//!
//! These tests pin states per scenario, never totals across the corpus: other branches
//! add cases and pending programs.

use std::collections::BTreeMap;
use std::path::Path;

use telos_conformance::extensions::{self, Extensions, Selection};
use telos_conformance::host::{
    self, Hook, HostAdapter, HostState, NoHost, Observed, ScenarioInput, ScenarioReport,
};
use telos_conformance::{JournalHost, Policy, Summary, cli};

fn open() -> Extensions {
    Extensions::open(&extensions::default_dir()).expect("the index loads")
}

/// Run the host checks of `programs` (pending ids) with `filters`.
fn run(
    host: &mut dyn HostAdapter,
    programs: &[&str],
    filters: &[&str],
) -> BTreeMap<String, (HostState, String)> {
    let ext = open();
    let programs: Vec<(String, String)> = programs
        .iter()
        .map(|p| (ext.feature_of(p).expect("listed").to_owned(), (*p).to_owned()))
        .collect();
    let filters: Vec<String> = filters.iter().map(|f| (*f).to_owned()).collect();
    host::run_checks(&ext, &programs, &filters, host)
        .into_iter()
        .map(|r| (r.key(), (r.state, r.detail)))
        .collect()
}

#[test]
fn the_catalogue_agrees_with_the_index() {
    let ext = open();
    assert_eq!(host::validate(&ext), Vec::<String>::new());
    assert_eq!(host::unlisted(&ext), Vec::<&str>::new());
    // Every pending durability program is host-checked: none is exempted by count.
    for id in ext.pending_files.iter().filter(|id| id.starts_with("durability/")) {
        assert!(host::check_for(id).is_some(), "{id} has no host checks");
    }
    // The scenarios the replay header documents (audit D2–D5) are all there.
    let replay = host::check_for("durability/replay").expect("replay");
    for id in ["D2", "D3", "D4", "D5"] {
        assert!(replay.scenarios.iter().any(|s| s.id == id), "replay lacks {id}");
    }
}

#[test]
fn deterministic_replay_scenarios_pass_on_the_journal() {
    let states = run(&mut JournalHost, &["durability/replay"], &[]);
    assert!(states.len() >= 5, "{states:?}");
    for (key, (state, detail)) in &states {
        assert_eq!(*state, HostState::Pass, "{key}: {detail}");
    }
    // Worker loss while waiting: same op_id, no second draft.
    assert!(states["durability/replay#D2"].1.contains("d2/0/1"), "{states:?}");
}

#[test]
fn commands_in_doubt_are_reconciled_not_retried() {
    let states = run(&mut JournalHost, &["durability/replay"], &["durability/replay#command"]);
    assert_eq!(states.len(), 1, "{states:?}");
    let (state, detail) = &states["durability/replay#command-in-doubt"];
    assert_eq!(*state, HostState::Pass, "{detail}");
    assert!(detail.contains("NotStarted") && detail.contains("MaybeDelivered(1)"), "{detail}");
}

#[test]
fn worker_loss_runs_its_source_and_cleans_up_after_recovery() {
    let states = run(&mut JournalHost, &["durability/worker-loss"], &[]);
    for key in ["no-cleanup-on-loss", "recover-completes", "recover-cancels"] {
        let (state, detail) = &states[&format!("durability/worker-loss#{key}")];
        assert_eq!(*state, HostState::Pass, "{key}: {detail}");
    }
    let (_, detail) = &states["durability/worker-loss#recover-cancels"];
    assert!(detail.contains("wl/0/2"), "{detail}");
}

#[test]
fn cleanup_programs_run_as_host_checks() {
    let programs =
        ["cleanup/cancel-while-suspended", "cleanup/masked-release", "cleanup/release-failure"];
    let states = run(&mut JournalHost, &programs, &[]);
    assert_eq!(states.len(), 4, "{states:?}");
    for (key, (state, detail)) in &states {
        assert_eq!(*state, HostState::Pass, "{key}: {detail}");
    }
    let (_, detail) = &states["cleanup/release-failure#secondary-cause"];
    assert!(detail.contains("Second"), "{detail}");
    // Without the hooks they stay pending.
    let states = run(&mut NoHost, &programs, &[]);
    assert!(states.values().all(|(s, _)| *s == HostState::Pending), "{states:?}");
}

/// The worker-loss program with `bracket` written in Telos, which loads today. It
/// exercises the scenario logic until the primitive lands.
const BRACKET_STAND_IN: &str = "effect Log =
    | Ev(label: String) -> Unit

fn bracket(acquire, release, body) {
    let r = acquire()
    body(r)
    release(r)
}

fn main() requires Log {
    bracket(fn() { Log.Ev(\"acq\") }, fn(r) { Log.Ev(\"rel\") }, fn(r) { Log.Ev(\"use\") })
}
";

fn worker_loss_on(source: &str, scenario: &str) -> Observed {
    let check = host::check_for("durability/worker-loss").expect("listed");
    let scenario = check.scenarios.iter().find(|s| s.id == scenario).expect("scenario");
    let dir = extensions::default_dir().join("pending");
    JournalHost.run(&ScenarioInput {
        program: check.program,
        source,
        scenario,
        pending_dir: Path::new(&dir),
    })
}

#[test]
fn worker_loss_scenarios_hold_on_a_loadable_stand_in() {
    for scenario in ["no-cleanup-on-loss", "recover-completes"] {
        let o = worker_loss_on(BRACKET_STAND_IN, scenario);
        assert_eq!(o.state, HostState::Pass, "{scenario}: {}", o.detail);
    }
    // A release before the body is caught.
    let early =
        BRACKET_STAND_IN.replace("    body(r)\n    release(r)", "    release(r)\n    body(r)");
    let o = worker_loss_on(&early, "no-cleanup-on-loss");
    assert_eq!(o.state, HostState::Fail, "{}", o.detail);
    // A second release after recovery is caught.
    let twice = BRACKET_STAND_IN.replace("    release(r)\n", "    release(r)\n    release(r)\n");
    let o = worker_loss_on(&twice, "recover-completes");
    assert_eq!(o.state, HostState::Fail, "{}", o.detail);
}

#[test]
fn collection_independence_holds_under_forced_collection() {
    let states = run(&mut JournalHost, &["durability/collection-independence"], &[]);
    let (state, detail) = &states["durability/collection-independence#baseline"];
    assert_eq!(*state, HostState::Pass, "{detail}");
    let (state, detail) = &states["durability/collection-independence#forced-collection"];
    assert_eq!(*state, HostState::Pass, "{detail}");
    // The collector really ran: "with 0 and N collections in memory", N > 3.
    let forced: u64 = detail
        .split("with 0 and ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .and_then(|n| n.parse().ok())
        .expect("a collection count");
    assert!(forced > 3, "{detail}");
}

/// A host without the collector hook leaves only the forced scenario pending.
struct JournalOnly;

impl HostAdapter for JournalOnly {
    fn supports(&self, hook: Hook) -> bool {
        hook == Hook::Journal
    }

    fn run(&mut self, input: &ScenarioInput<'_>) -> Observed {
        JournalHost.run(input)
    }
}

#[test]
fn a_host_without_the_collector_hook_leaves_forced_collection_pending() {
    let states = run(&mut JournalOnly, &["durability/collection-independence"], &[]);
    assert_eq!(states["durability/collection-independence#baseline"].0, HostState::Pass);
    let (state, detail) = &states["durability/collection-independence#forced-collection"];
    assert_eq!(*state, HostState::Pending);
    assert!(detail.contains("forced-collection"), "{detail}");
}

/// The collection-independence program with garbage on every iteration: closures
/// capturing the loop scope. Forced collection must not change its trace either.
const GARBAGE: &str = "effect Log =
    | Ev(label: String) -> Unit

fn main() requires Log {
    mut items = 0
    for label in [\"a\", \"b\", \"c\"] {
        let f = fn() { label }
        let g = fn() { f() }
        Log.Ev(g())
        items += 1
    }
    items
}
";

#[test]
fn forced_collection_holds_on_a_program_that_makes_garbage() {
    let check = host::check_for("durability/collection-independence").expect("listed");
    let scenario = check.scenarios.iter().find(|s| s.id == "forced-collection").expect("listed");
    let dir = extensions::default_dir().join("pending");
    let o = JournalHost.run(&ScenarioInput {
        program: check.program,
        source: GARBAGE,
        scenario,
        pending_dir: Path::new(&dir),
    });
    assert_eq!(o.state, HostState::Pass, "{}", o.detail);
}

#[test]
fn without_a_host_every_scenario_is_pending() {
    let states = run(&mut NoHost, &["durability/replay", "durability/worker-loss"], &[]);
    assert!(!states.is_empty());
    assert!(states.values().all(|(s, _)| *s == HostState::Pending), "{states:?}");
}

/// A host that supports every hook and panics or fails on demand.
struct Scripted(&'static str);

impl HostAdapter for Scripted {
    fn supports(&self, _: Hook) -> bool {
        true
    }

    fn run(&mut self, input: &ScenarioInput<'_>) -> Observed {
        match self.0 {
            "panic" => panic!("boom in {}", input.scenario.id),
            "fail" => Observed::fail("nope"),
            _ => Observed::pass("ok"),
        }
    }
}

#[test]
fn panics_fail_and_hooks_gate_running() {
    let states = run(&mut Scripted("panic"), &["durability/collection-independence"], &[]);
    assert!(
        states.values().all(|(s, d)| *s == HostState::Fail && d.contains("boom")),
        "{states:?}"
    );
    let states = run(&mut Scripted("pass"), &["durability/collection-independence"], &[]);
    assert!(states.values().all(|(s, _)| *s == HostState::Pass), "{states:?}");
}

fn selection(programs: &[&str]) -> Selection {
    let ext = open();
    let mut s = ext.select(&[], extensions::Polarity::Both).expect("selects");
    s.cases.clear();
    s.pending.retain(|(_, p)| programs.contains(&p.id.as_str()));
    s
}

#[test]
fn strict_passes_only_when_every_selected_program_passes() {
    let sel = selection(&["durability/replay"]);
    let summary = Summary::default();
    let pass = |state| ScenarioReport {
        program: "durability/replay".into(),
        scenario: "D2".into(),
        feature: String::new(),
        spec: String::new(),
        expect: String::new(),
        state,
        detail: String::new(),
    };
    assert!(cli::extension_passes(&sel, &summary, &[pass(HostState::Pass)], Policy::Strict));
    assert!(!cli::extension_passes(&sel, &summary, &[pass(HostState::Pending)], Policy::Strict));
    assert!(cli::extension_passes(&sel, &summary, &[pass(HostState::Pending)], Policy::Lenient));
    assert!(!cli::extension_passes(&sel, &summary, &[pass(HostState::Fail)], Policy::Lenient));
    // Nothing ran at all.
    assert!(!cli::extension_passes(&sel, &summary, &[], Policy::Strict));
    // A program without host checks keeps a strict run failing.
    let both = selection(&["durability/replay", "cleanup/file-open"]);
    assert!(!cli::extension_passes(&both, &summary, &[pass(HostState::Pass)], Policy::Strict));
}

/// Run `program#scenario` on the journal host against `source` instead of the corpus file.
fn scenario_on(program: &str, scenario: &str, source: &str) -> Observed {
    let check = host::check_for(program).expect("listed");
    let scenario = check.scenarios.iter().find(|s| s.id == scenario).expect("scenario");
    let dir = extensions::default_dir().join("pending");
    JournalHost.run(&ScenarioInput {
        program: check.program,
        source,
        scenario,
        pending_dir: Path::new(&dir),
    })
}

#[test]
fn every_pending_program_has_scenarios_the_journal_host_implements() {
    let ext = open();
    for id in &ext.pending_files {
        let check = host::check_for(id).unwrap_or_else(|| panic!("{id} has no host checks"));
        let source = std::fs::read_to_string(
            extensions::default_dir().join("pending").join(format!("{id}.telos")),
        )
        .expect("source");
        for s in check.scenarios {
            assert!(s.needs.iter().all(|h| JournalHost.supports(*h)), "{id}#{}", s.id);
            let o = scenario_on(id, s.id, &source);
            assert_eq!(o.state, HostState::Pass, "{id}#{}: {}", s.id, o.detail);
        }
    }
}

#[test]
fn an_unknown_scenario_is_pending_and_keeps_strict_failing() {
    const UNKNOWN: host::Scenario =
        host::Scenario { id: "no-such", spec: "", expect: "", needs: &[] };
    let dir = extensions::default_dir().join("pending");
    let o = JournalHost.run(&ScenarioInput {
        program: "durability/replay",
        source: "",
        scenario: &UNKNOWN,
        pending_dir: Path::new(&dir),
    });
    assert_eq!(o.state, HostState::Pending, "{}", o.detail);
}

/// Mutate the corpus source of `program` and expect `scenario` to fail.
fn mutant_fails(program: &str, scenario: &str, from: &str, to: &str) {
    let path = extensions::default_dir().join("pending").join(format!("{program}.telos"));
    let source = std::fs::read_to_string(path).expect("source");
    assert!(source.contains(from), "{program} lacks {from:?}");
    let o = scenario_on(program, scenario, &source.replacen(from, to, 1));
    assert_eq!(o.state, HostState::Fail, "{program}#{scenario} passed a mutant: {}", o.detail);
}

#[test]
fn scenarios_reject_mutated_programs() {
    // Aliases that are not aliases: (1, 1, 1).
    mutant_fails(
        "ownership/heap-counter-aliases",
        "discharged",
        "let alias = a",
        "let alias = counter()",
    );
    mutant_fails(
        "ownership/heap-counter-aliases",
        "collected-and-journaled",
        "let alias = a",
        "let alias = counter()",
    );
    // Both children asking the same thing; a result of the wrong shape.
    let (a, b) = ("fn() { Log.Ev(\"a\") }", "fn() { Log.Ev(\"b\") }");
    mutant_fails("concurrency/scheduling-order", "fork-order", a, b);
    mutant_fails(
        "concurrency/scheduling-order",
        "any-answer-order",
        "(a.Join, b.Join)",
        "(a.Join, 1)",
    );
    mutant_fails("concurrency/scheduling-order", "journaled", b, a);
    // No failing child: nothing is withdrawn.
    mutant_fails("concurrency/fail-fast", "runtime-cancel", "fn() { Boom }", "fn() { 1 }");
    mutant_fails("concurrency/fail-fast", "journaled", "fn() { Boom }", "fn() { 1 }");
    // The timer listed first.
    mutant_fails(
        "concurrency/selective-waiting",
        "ready-together",
        "[message, timeout]",
        "[timeout, message]",
    );
    // No release.
    mutant_fails("cleanup/masked-release", "masked", "fn(_) { Log.Ev(\"rel\") }", "fn(_) { () }");
    mutant_fails("cleanup/release-failure", "secondary-cause", "fn(_) { Second }", "fn(_) { () }");
    // Recursion that ends.
    mutant_fails(
        "control/recursion-limit",
        "limit-outcome",
        "deep(1000000000)\n}\n\nfn guarded",
        "deep(10)\n}\n\nfn guarded",
    );
}
