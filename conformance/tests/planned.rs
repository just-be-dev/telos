//! The planned corpus (`conformance/planned`): cases for specified behaviour that is
//! not implemented yet. No strict run includes them. These tests keep them well formed
//! and make sure a case moves to `conformance/extensions` once it passes.

mod support;

use std::path::{Path, PathBuf};

use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::extensions::Extensions;
use telos_conformance::format::LoadOutcome;
use telos_conformance::{
    CheckedLoad, Implementation, LoadLocations, Settings, Strictness, SyntaxParser, TelosChecker,
    TelosRuntime, Verdict, checked_parser, run_case_with,
};

use support::{Quirks, oracle};

type Telos = Implementation<SyntaxParser<CheckedLoad>, TelosChecker, TelosRuntime>;

const SETTINGS: Settings =
    Settings { strictness: Strictness::Normative, load_locations: LoadLocations::UnpinnedWhenNull };

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("planned")
}

fn open() -> (Extensions, Vec<LoadedCase>) {
    let planned = Extensions::open(&dir()).expect("the planned index loads");
    let cases = corpus::load(&planned.cases_dir(), &[]).expect("every planned case decodes");
    (planned, cases)
}

#[test]
fn the_index_agrees_with_the_files() {
    let (planned, cases) = open();
    assert_eq!(planned.validate(&cases), Vec::<String>::new());
}

#[test]
fn every_planned_case_is_consistent() {
    let (_, cases) = open();
    for c in &cases {
        let report = run_case_with(&mut oracle(&c.case, Quirks::default()), c, SETTINGS);
        assert!(
            report.items.iter().all(|i| i.verdict == Verdict::Pass),
            "{}: {:?}",
            c.id,
            report.items
        );
    }
}

/// Only positive cases can tell: a rejection case already "passes" when the program is
/// rejected for using a type that does not exist yet.
#[test]
fn a_planned_case_that_passes_has_to_move() {
    let (_, cases) = open();
    let mut telos: Telos = Implementation {
        parser: checked_parser(),
        checker: TelosChecker,
        runtime: TelosRuntime::default(),
    };
    for c in cases.iter().filter(|c| c.case.load == LoadOutcome::Ok) {
        let report = run_case_with(&mut telos, c, SETTINGS);
        assert!(
            report.items.iter().any(|i| i.verdict != Verdict::Pass),
            "{} passes: move it to conformance/extensions (see conformance/planned/README.md)",
            c.id
        );
    }
}
