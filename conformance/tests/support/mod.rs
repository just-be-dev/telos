//! An oracle implementation that answers every operation from a case's own
//! expectations. Running a case against its oracle must pass; running a mutated case
//! against the original's oracle must report the mutation. This exercises the whole
//! runner (loading, checking, signatures, calls, scripts, token reuse and location
//! conversion) without a Telos implementation.

#![allow(dead_code, unreachable_pub, missing_docs)]

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::format::{
    Case, Exchange, Failure, LoadOutcome, Outcome, Run, Signature, Value,
};
use telos_conformance::loc::offset_of;
use telos_conformance::{
    CheckDiagnostic, CheckReport, Checker, Component, Failed, Implementation, Parser, Pending,
    Returned, Runtime, State, Step,
};
use telos_core::{Source, Span};

pub fn corpus() -> Vec<LoadedCase> {
    corpus::load(&corpus::default_dir(), &[]).expect("the corpus loads")
}

pub fn find<'a>(cases: &'a [LoadedCase], id: &str) -> &'a LoadedCase {
    cases.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no case {id}"))
}

/// A copy of `loaded` with its expectations edited.
pub fn mutate(loaded: &LoadedCase, edit: impl FnOnce(&mut Case)) -> LoadedCase {
    let mut case = loaded.case.clone();
    edit(&mut case);
    assert!(case.validate().is_empty(), "mutation keeps the case valid: {:?}", case.validate());
    LoadedCase {
        id: loaded.id.clone(),
        case,
        source: loaded.source.clone(),
        modules: loaded.modules.clone(),
    }
}

fn span(source: &Source, f: &Failure) -> Option<Span> {
    f.loc.map(|loc| Span::empty(offset_of(source, loc).expect("fixture loc lies in the source")))
}

pub fn failed(source: &Source, f: &Failure) -> Failed {
    Failed { kind: f.kind, span: span(source, f), message: f.message.clone() }
}

/// Knobs for synthetic misbehaviour.
#[derive(Clone, Copy, Debug, Default)]
pub struct Quirks {
    /// Reusing a token succeeds instead of failing.
    pub reusable_tokens: bool,
    /// `start` is not implemented.
    pub no_start: bool,
    /// Loading fails with a syntax error at 1:1.
    pub fail_load: bool,
}

pub struct OracleParser {
    pub case: Case,
    pub quirks: Quirks,
}

pub struct Program {
    source: Source,
    case: Case,
    next: Cell<usize>,
    used: RefCell<HashSet<Token>>,
}

impl Parser for OracleParser {
    type Program = Program;
    fn load(&mut self, source: &Source) -> Step<Result<Program, Failed>> {
        if self.quirks.fail_load {
            return Ok(Err(Failed::new(
                telos_conformance::format::FailureKind::Syntax,
                Some(Span::empty(0)),
            )));
        }
        Ok(match &self.case.load {
            LoadOutcome::Failure(f) => Err(failed(source, f)),
            LoadOutcome::Ok => Ok(Program {
                source: source.clone(),
                case: self.case.clone(),
                next: Cell::new(0),
                used: RefCell::new(HashSet::new()),
            }),
        })
    }

    /// The oracle answers from the case, so a module graph loads like its entry.
    fn load_modules(
        &mut self,
        source: &Source,
        _modules: &[(String, Source)],
    ) -> Step<Result<Program, Failed>> {
        self.load(source)
    }
}

pub struct OracleChecker(pub Case);

impl Checker for OracleChecker {
    fn check(&mut self, source: &Source) -> Step<CheckReport> {
        let Some(c) = &self.0.check else {
            return Err(Pending::new(Component::Checker, "no expectation"));
        };
        Ok(CheckReport {
            status: c.status,
            diagnostics: c
                .diagnostics
                .iter()
                .map(|d| CheckDiagnostic {
                    code: d.code.clone(),
                    severity: d.severity,
                    span: d.loc.map(|l| Span::empty(offset_of(source, l).expect("loc in source"))),
                    message: d.message.clone(),
                })
                .collect(),
            types: c.types.clone(),
        })
    }

    fn check_modules(
        &mut self,
        source: &Source,
        _modules: &[(String, Source)],
    ) -> Step<CheckReport> {
        self.check(source)
    }
}

/// (run index, script step index); `step == script.len()` for a final pending request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token {
    run: usize,
    step: usize,
}

pub struct OracleRuntime {
    pub quirks: Quirks,
}

impl Program {
    fn next_run(&self) -> (usize, &Run) {
        let i = self.next.get();
        self.next.set(i + 1);
        (i, &self.case.runs[i])
    }

    /// The state before step `from` (skipping reuse steps).
    fn state_at(&self, run: usize, from: usize) -> Result<State<Token>, Failed> {
        let r = &self.case.runs[run];
        let script = r.script.as_deref().unwrap_or_default();
        for (step, ex) in script.iter().enumerate().skip(from) {
            match ex {
                Exchange::Resume { request, .. } | Exchange::Cancel { request } => {
                    return Ok(State::Suspended {
                        request: request.clone(),
                        token: Token { run, step },
                    });
                }
                Exchange::Reuse { .. } => {}
            }
        }
        match &r.expect {
            Outcome::Value { value, display } => {
                Ok(State::Done(Returned { value: value.clone(), display: display.clone() }))
            }
            Outcome::Failure(f) => Err(failed(&self.source, f)),
            Outcome::Pending(request) => Ok(State::Suspended {
                request: request.clone(),
                token: Token { run, step: script.len() },
            }),
            // Only reached by reusing a cancelled token with `reusable_tokens`.
            Outcome::Cancelled => Ok(State::Done(Value::Unit.into())),
        }
    }

    /// The failure of reusing `token`, from the first reuse step after it.
    fn reuse_failure(&self, token: Token) -> Failed {
        let script = self.case.runs[token.run].script.as_deref().unwrap_or_default();
        script
            .iter()
            .skip(token.step)
            .find_map(|ex| match ex {
                Exchange::Reuse { expect, .. } => Some(failed(&self.source, expect)),
                _ => None,
            })
            .unwrap_or_else(|| Failed::host("token reused, and the case has no reuse step"))
    }

    fn consume(&self, token: Token, quirks: Quirks) -> Result<(), Failed> {
        if self.used.borrow_mut().insert(token) || quirks.reusable_tokens {
            Ok(())
        } else {
            Err(self.reuse_failure(token))
        }
    }
}

impl Runtime<Program> for OracleRuntime {
    type Token = Token;

    fn signature(&mut self, p: &Program, entry: &str) -> Step<Result<Signature, Failed>> {
        let sigs = p.case.signatures.as_ref().expect("asked only for recorded signatures");
        Ok(Ok(sigs[entry].clone()))
    }

    fn call(&mut self, p: &Program, entry: &str, args: &[Value]) -> Step<Result<Returned, Failed>> {
        let (_, run) = p.next_run();
        assert_eq!((run.entry.as_str(), run.args.as_slice()), (entry, args));
        Ok(match &run.expect {
            Outcome::Value { value, display } => {
                Ok(Returned { value: value.clone(), display: display.clone() })
            }
            Outcome::Failure(f) => Err(failed(&p.source, f)),
            other => panic!("a call ends with {other:?}"),
        })
    }

    fn start(
        &mut self,
        p: &Program,
        entry: &str,
        args: &[Value],
        capabilities: &[String],
    ) -> Step<Result<State<Token>, Failed>> {
        let (i, run) = p.next_run();
        if self.quirks.no_start {
            return Err(Pending::new(Component::Runtime, "start"));
        }
        assert_eq!(run.entry, entry);
        assert_eq!(run.args, args);
        assert_eq!(run.capabilities.as_deref().unwrap_or_default(), capabilities);
        Ok(p.state_at(i, 0))
    }

    fn resume(
        &mut self,
        p: &Program,
        token: &Token,
        _: &Value,
    ) -> Step<Result<State<Token>, Failed>> {
        Ok(p.consume(*token, self.quirks).and_then(|()| p.state_at(token.run, token.step + 1)))
    }

    fn cancel(&mut self, p: &Program, token: &Token) -> Step<Result<(), Failed>> {
        Ok(p.consume(*token, self.quirks))
    }
}

pub type Oracle = Implementation<OracleParser, OracleChecker, OracleRuntime>;

/// The oracle of `case`, with `quirks`.
pub fn oracle(case: &Case, quirks: Quirks) -> Oracle {
    Implementation {
        parser: OracleParser { case: case.clone(), quirks },
        checker: OracleChecker(case.clone()),
        runtime: OracleRuntime { quirks },
    }
}
