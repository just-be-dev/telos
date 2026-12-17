//! The extension corpus: its index, feature selection and the unpinned-location rule.

mod support;

use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::extensions::{self, Extensions, Need, Polarity};
use telos_conformance::format::{FailureKind, LoadOutcome};
use telos_conformance::{
    Failed, LoadLocations, Parser, Settings, Step, Strictness, Verdict, run_case_with,
};
use telos_core::{Source, Span};

use support::{OracleParser, Quirks, oracle};

fn open() -> (Extensions, Vec<LoadedCase>) {
    let ext = Extensions::open(&extensions::default_dir()).expect("the index loads");
    let cases = corpus::load(&ext.cases_dir(), &[]).expect("every extension case decodes");
    (ext, cases)
}

const UNPINNED: Settings = Settings {
    strictness: Strictness::Informative,
    load_locations: LoadLocations::UnpinnedWhenNull,
};

#[test]
fn the_index_agrees_with_the_files() {
    let (ext, cases) = open();
    assert_eq!(ext.validate(&cases), Vec::<String>::new());
    assert_eq!(cases.len(), 187);
    assert_eq!(ext.index.bullets.len(), 14);
    assert_eq!(ext.pending_files.len(), 12);
    let positive = cases.iter().filter(|c| c.case.load == LoadOutcome::Ok).count();
    assert_eq!((positive, cases.len() - positive), (70, 117));
}

#[test]
fn pending_programs_say_what_they_need() {
    let (ext, _) = open();
    let all = ext.select(&[], Polarity::Both).expect("selects");
    let host = all.pending.iter().filter(|(_, p)| p.needs == Need::HostProtocol).count();
    assert_eq!((host, all.pending.len() - host), (12, 0));
    assert!(all.pending.iter().all(|(_, p)| !p.gap.is_empty()));
}

#[test]
fn features_select_their_cases_by_polarity() {
    let (ext, _) = open();
    let id = "control-transfers".to_owned();
    let bullet = ext.index.bullets.iter().find(|b| b.id == id).expect("bullet");
    let both = ext.select(std::slice::from_ref(&id), Polarity::Both).expect("selects");
    let neg = ext.select(std::slice::from_ref(&id), Polarity::Negative).expect("selects");
    let pos = ext.select(std::slice::from_ref(&id), Polarity::Positive).expect("selects");
    assert_eq!(both.cases.len(), bullet.positive.len() + bullet.negative.len());
    assert!(neg.cases.iter().all(|c| bullet.negative.contains(c)));
    assert!(pos.cases.iter().all(|c| bullet.positive.contains(c)));
    assert_eq!(neg.cases.len() + pos.cases.len(), both.cases.len());
    assert!(ext.select(&["no-such-feature".to_owned()], Polarity::Both).is_err());
}

#[test]
fn a_mislisted_case_is_reported() {
    let (mut ext, cases) = open();
    let b = &mut ext.index.bullets[0];
    let moved = b.negative.pop().expect("a negative case");
    b.positive.push(moved.clone());
    let problems = ext.validate(&cases);
    assert!(problems.iter().any(|p| p.contains(&moved) && p.contains("positive")), "{problems:?}");
}

#[test]
fn every_extension_case_passes_against_its_oracle() {
    let (_, cases) = open();
    for c in &cases {
        let report = run_case_with(&mut oracle(&c.case, Quirks::default()), c, UNPINNED);
        assert!(
            report.items.iter().all(|i| i.verdict == Verdict::Pass),
            "{}: {:?}",
            c.id,
            report.items
        );
    }
}

/// The oracle parser, but every load failure carries a location.
struct Located(OracleParser);

impl Parser for Located {
    type Program = <OracleParser as Parser>::Program;
    fn load(&mut self, source: &Source) -> Step<Result<Self::Program, Failed>> {
        self.0.load(source).map(|r| {
            r.map_err(|f| {
                Failed::new(
                    f.kind,
                    Some(Span::empty(u32::try_from(source.text().len() / 2).expect("small"))),
                )
            })
        })
    }
}

fn negatives(cases: &[LoadedCase], kind: FailureKind) -> impl Iterator<Item = &LoadedCase> {
    cases.iter().filter(move |c| match &c.case.load {
        LoadOutcome::Failure(f) => f.kind == kind,
        LoadOutcome::Ok => false,
    })
}

#[test]
fn an_unpinned_location_accepts_any_location_but_not_any_kind() {
    let (_, cases) = open();
    let c = negatives(&cases, FailureKind::Runtime).next().expect("a runtime-kind rejection");
    let located = |case| {
        let o = oracle(case, Quirks::default());
        telos_conformance::Implementation {
            parser: Located(o.parser),
            checker: o.checker,
            runtime: o.runtime,
        }
    };

    let report = run_case_with(&mut located(&c.case), c, UNPINNED);
    assert!(report.items.iter().all(|i| i.verdict == Verdict::Pass), "{:?}", report.items);

    // The core rule still holds when asked for: null means "no location".
    let pinned = Settings { load_locations: LoadLocations::Pinned, ..UNPINNED };
    let report = run_case_with(&mut located(&c.case), c, pinned);
    assert!(report.items.iter().any(|i| matches!(i.verdict, Verdict::Fail(_))));

    // A parse error is not the semantic rejection the case asks for.
    let syntax = Quirks { fail_load: true, ..Quirks::default() };
    let report = run_case_with(&mut oracle(&c.case, syntax), c, UNPINNED);
    assert!(
        report.items.iter().any(|i| matches!(i.verdict, Verdict::Fail(_))),
        "{:?}",
        report.items
    );
}

#[test]
fn accepting_a_negative_case_fails_it() {
    let (_, cases) = open();
    let negative = negatives(&cases, FailureKind::Runtime).next().expect("a rejection");
    let positive = cases.iter().find(|c| c.case.load == LoadOutcome::Ok).expect("a positive");
    // An implementation that loads the rejected source (answering like a loadable case).
    let mut lenient = oracle(&positive.case, Quirks::default());
    let report = run_case_with(&mut lenient, negative, UNPINNED);
    assert!(report.items.iter().any(|i| matches!(i.verdict, Verdict::Fail(_))));
}
