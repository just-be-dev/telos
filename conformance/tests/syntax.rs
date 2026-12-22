//! The real parser adapter ([`SyntaxParser`]) against both corpora: syntax errors are
//! judged, and a source that parses is never reported as loaded.

mod support;

use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::extensions::{self, Extensions};
use telos_conformance::format::{FailureKind, LoadOutcome, Tier};
use telos_conformance::syntax::SEMANTIC_LOAD;
use telos_conformance::{
    Component, Implementation, Item, LoadLocations, NoChecker, NoRuntime, Settings, Strictness,
    Subject, SyntaxParser, Verdict, run_case_with,
};

fn imp() -> Implementation<SyntaxParser, NoChecker, NoRuntime> {
    Implementation { parser: SyntaxParser::new(), checker: NoChecker, runtime: NoRuntime }
}

fn load_item(c: &LoadedCase, settings: Settings) -> Item {
    let report = run_case_with(&mut imp(), c, settings);
    report.items.into_iter().find(|i| i.subject == Subject::Load).expect("a load item")
}

fn expects_syntax(c: &LoadedCase) -> bool {
    matches!(&c.case.load, LoadOutcome::Failure(f) if f.kind == FailureKind::Syntax)
}

fn is_semantic_pending(v: &Verdict) -> bool {
    matches!(v, Verdict::Pending(p) if p.component == Component::Parser && p.feature == SEMANTIC_LOAD)
}

/// Every core case: syntax rejections pass with their location and message, every other
/// load is pending on the semantic gate, and nothing fails.
#[test]
fn the_core_corpus_passes_every_syntax_case_and_leaves_the_rest_pending() {
    let cases = support::corpus();
    let settings = Settings::from(Strictness::Informative);
    let (mut pass, mut pending) = ((0, 0), 0);
    for c in &cases {
        let item = load_item(c, settings);
        // Legacy: the prototype rejects every `type` declaration and match
        // guards; this parser follows the spec (§8.2, §2.3.4) and parses them, so
        // their loads wait on the semantic gate.
        let parsed_by_spec =
            matches!(c.id.as_str(), "aliases/type-alias-declaration" | "patterns/guard");
        if expects_syntax(c) && !parsed_by_spec {
            assert_eq!(item.verdict, Verdict::Pass, "{}", c.id);
            match item.tier {
                Tier::Normative => pass.0 += 1,
                Tier::Legacy => pass.1 += 1,
            }
        } else {
            assert!(is_semantic_pending(&item.verdict), "{}: {:?}", c.id, item.verdict);
            pending += 1;
        }
    }
    assert_eq!((pass, pending), ((9, 0), 79));
}

/// The extension corpus is spec-derived syntax the TS-parity parser mostly rejects: those
/// loads fail honestly. A source that parses is still pending, even where the case
/// expects a syntax failure (the semantic gate might raise it).
#[test]
fn extension_loads_fail_on_unsupported_syntax_and_never_pass_on_a_parse() {
    let ext = Extensions::open(&extensions::default_dir()).expect("the index loads");
    let cases = corpus::load(&ext.cases_dir(), &[]).expect("extension cases decode");
    let settings = Settings {
        strictness: Strictness::Normative,
        load_locations: LoadLocations::UnpinnedWhenNull,
    };
    let (mut pass, mut fail, mut pending) = (Vec::new(), 0, Vec::new());
    for c in &cases {
        match load_item(c, settings).verdict {
            Verdict::Pass => pass.push(c.id.as_str()),
            Verdict::Fail(_) => fail += 1,
            v => {
                assert!(is_semantic_pending(&v), "{}: {v:?}", c.id);
                pending.push(c.id.as_str());
            }
        }
    }
    // The passes are syntax rejections (`while` is a reserved word: audit decision P2;
    // only a name or field path is interpolated: audit decision P7; places and index
    // brackets: §5.3.1; chained ranges and non-literal or open range patterns:
    // §2.3.7; a missing or doubled `|` between operation cases, or a missing one before a case on its own line: §5;
    // an instance in type position: §5.9; a trailing closure in a header, twice, as a record or before `<|`: §3.1.1), plus the module graphs the linker rejects before any checking
    // (names, privacy, opaque types and the graph itself: §11.5).
    assert_eq!(
        pass,
        [
            "callables/trailing-closure-in-header",
            "callables/trailing-closure-left-pipe",
            "callables/trailing-closure-record",
            "callables/trailing-closure-twice",
            "control/reserved-keyword",
            "data/indexed-call-target",
            "data/indexed-comma",
            "data/indexed-optional",
            "data/indexed-parenthesized-target",
            "data/range-chained",
            "data/range-pattern-binding",
            "data/range-pattern-open",
            "declarations/doubled-alternative-bar",
            "declarations/doubled-leading-pipe",
            "declarations/empty-case",
            "declarations/missing-separator",
            "declarations/own-line-first-alternative",
            "declarations/own-line-first-case",
            "declarations/trailing-pipe",
            "descriptions/explicit-receiver",
            "guards/guard-on-impl-clause",
            "interpolation/escape-and-rejection",
            "modules/binding-collision",
            "modules/import-cycle",
            "modules/opaque-construct",
            "modules/opaque-match",
            "modules/private-member",
            "modules/private-qualified",
            "modules/unknown-member",
            "modules/unresolved-module",
            "modules/wildcard"
        ]
    );
    // Records, tagged unions and Option parse. No totals: other features add parses.
    for id in ["data/records", "data/tagged-unions", "option/values", "option/propagation"] {
        assert!(pending.contains(&id), "{id}");
    }
    assert_eq!(pass.len() + fail + pending.len(), cases.len());
}
