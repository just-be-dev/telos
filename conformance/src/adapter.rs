//! The seam between the runner and an implementation of Telos.
//!
//! An implementation plugs in as three parts, one per future crate, combined in an
//! [`Implementation`]:
//!
//! - [`Parser`]: load a [`Source`] into a program (parse and build declarations);
//! - [`Checker`]: the static checker's report for a [`Source`];
//! - [`Runtime`]: signatures, eager calls and host-driven executions of a program.
//!
//! Every operation returns a [`Step`]: `Err(Pending)` says the implementation does not
//! do this yet, so the runner marks the item *pending* instead of failing it. Every
//! [`Runtime`] method defaults to pending, so a runtime can grow one operation at a time;
//! [`NoParser`], [`NoChecker`] and [`NoRuntime`] stand in for parts that do not exist.
//!
//! Values cross the seam in fixture form ([`Value`], [`Request`]). Locations cross as
//! byte [`Span`]s into the [`Source`] the runner passed in; the runner converts them to
//! fixture locations (see [`crate::loc`]), so no adapter has to get columns right.

use std::borrow::Cow;
use std::convert::Infallible;
use std::fmt;

use telos_core::{Source, Span};

use crate::format::{CheckStatus, FailureKind, Request, Severity, Signature, Value};

/// The part of an implementation an operation belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Component {
    /// Loading: parsing and building declarations.
    Parser,
    /// The static checker.
    Checker,
    /// Signatures, calls and executions.
    Runtime,
}

impl Component {
    /// `parser`, `checker` or `runtime`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Parser => "parser",
            Self::Checker => "checker",
            Self::Runtime => "runtime",
        }
    }
}

/// The implementation does not support an operation yet.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pending {
    /// The part that is missing.
    pub component: Component,
    /// What is missing, e.g. `start` or `effect handlers`.
    pub feature: Cow<'static, str>,
}

impl Pending {
    /// `feature` of `component` is not implemented.
    #[must_use]
    pub fn new(component: Component, feature: impl Into<Cow<'static, str>>) -> Self {
        Self { component, feature: feature.into() }
    }
}

impl fmt::Display for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.component.as_str(), self.feature)
    }
}

/// The result of an adapter operation: done, or [`Pending`].
pub type Step<T> = Result<T, Pending>;

/// A Telos failure as an implementation reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    /// `syntax`, `runtime` or `host`.
    pub kind: FailureKind,
    /// Where, as bytes of the source; `None` for host failures and unlocated ones.
    pub span: Option<Span>,
    /// The implementation's wording (informative).
    pub message: Option<String>,
}

impl Failed {
    /// A failure without a message.
    #[must_use]
    pub const fn new(kind: FailureKind, span: Option<Span>) -> Self {
        Self { kind, span, message: None }
    }

    /// A host failure (no location).
    #[must_use]
    pub fn host(message: impl Into<String>) -> Self {
        Self { kind: FailureKind::Host, span: None, message: Some(message.into()) }
    }

    /// Attach the wording.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }
}

/// A value an entry returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Returned {
    /// The value, in fixture form.
    pub value: Value,
    /// The implementation's rendering of it (informative, like `formatValue`).
    pub display: Option<String>,
}

impl From<Value> for Returned {
    fn from(value: Value) -> Self {
        Self { value, display: None }
    }
}

/// An execution's state after `start` or `resume`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State<T> {
    /// Completed with a value.
    Done(Returned),
    /// Waiting on `request`; complete it through `token`.
    Suspended {
        /// The effect operation.
        request: Request,
        /// The one-shot token that answers it.
        token: T,
    },
}

/// A checker diagnostic as an implementation reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckDiagnostic {
    /// The stable code.
    pub code: String,
    /// Its severity.
    pub severity: Severity,
    /// Where, as bytes of the source.
    pub span: Option<Span>,
    /// The wording (informative).
    pub message: Option<String>,
}

impl From<&telos_core::Diagnostic> for CheckDiagnostic {
    fn from(d: &telos_core::Diagnostic) -> Self {
        Self {
            code: d.code.as_str().to_owned(),
            severity: d.severity.into(),
            span: d.span,
            message: Some(d.message.clone()),
        }
    }
}

/// A checker report as an implementation reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// The verdict.
    pub status: CheckStatus,
    /// Diagnostics in report order.
    pub diagnostics: Vec<CheckDiagnostic>,
    /// Informative renderings of top-level types, by name.
    pub types: Option<std::collections::BTreeMap<String, String>>,
}

/// Loads sources into programs.
pub trait Parser {
    /// A loaded program; every run of a case uses the same one.
    type Program;

    /// Parse `source` and build its declarations.
    fn load(&mut self, source: &Source) -> Step<Result<Self::Program, Failed>>;

    /// Load the module graph whose entry is `source` (the module `main`) and whose
    /// other modules are `modules`, by logical path (§11.5); the runner is the host.
    /// Spans are in `source`'s own space; a span in another module is `None`.
    fn load_modules(
        &mut self,
        source: &Source,
        modules: &[(String, Source)],
    ) -> Step<Result<Self::Program, Failed>> {
        let _ = (source, modules);
        Err(Pending::new(Component::Parser, "modules"))
    }
}

/// The static checker.
pub trait Checker {
    /// Check `source`. Only called for cases whose source parses.
    fn check(&mut self, source: &Source) -> Step<CheckReport>;

    /// Check the module graph of `source` and `modules`, as [`Parser::load_modules`]
    /// loads it: linking errors are reported like the checker's.
    fn check_modules(
        &mut self,
        source: &Source,
        modules: &[(String, Source)],
    ) -> Step<CheckReport> {
        let _ = (source, modules);
        Err(Pending::new(Component::Checker, "modules"))
    }
}

/// Runs programs loaded by a [`Parser`] whose `Program` is `P`.
///
/// Every method defaults to pending.
#[allow(unused_variables)]
pub trait Runtime<P> {
    /// A one-shot token for a suspended execution. The runner keeps the last consumed
    /// token to test that reusing it fails.
    type Token;

    /// The contract of `entry`.
    fn signature(&mut self, program: &P, entry: &str) -> Step<Result<Signature, Failed>> {
        Err(Pending::new(Component::Runtime, "signature"))
    }

    /// Call `entry` eagerly, with no host capabilities.
    fn call(&mut self, program: &P, entry: &str, args: &[Value]) -> Step<Result<Returned, Failed>> {
        Err(Pending::new(Component::Runtime, "call"))
    }

    /// Start an execution of `entry`, granting `capabilities`.
    fn start(
        &mut self,
        program: &P,
        entry: &str,
        args: &[Value],
        capabilities: &[String],
    ) -> Step<Result<State<Self::Token>, Failed>> {
        Err(Pending::new(Component::Runtime, "start"))
    }

    /// Answer the request `token` was issued for.
    fn resume(
        &mut self,
        program: &P,
        token: &Self::Token,
        answer: &Value,
    ) -> Step<Result<State<Self::Token>, Failed>> {
        Err(Pending::new(Component::Runtime, "resume"))
    }

    /// Cancel the execution `token` belongs to.
    fn cancel(&mut self, program: &P, token: &Self::Token) -> Step<Result<(), Failed>> {
        Err(Pending::new(Component::Runtime, "cancel"))
    }
}

/// No parser yet: every load is pending, so no program ever exists.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoParser;

impl Parser for NoParser {
    type Program = Infallible;
    fn load(&mut self, _: &Source) -> Step<Result<Infallible, Failed>> {
        Err(Pending::new(Component::Parser, "load"))
    }
}

/// No checker yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoChecker;

impl Checker for NoChecker {
    fn check(&mut self, _: &Source) -> Step<CheckReport> {
        Err(Pending::new(Component::Checker, "check"))
    }
}

/// No runtime yet: every operation is pending.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRuntime;

impl<P> Runtime<P> for NoRuntime {
    type Token = Infallible;
}

/// An implementation under test: a parser, a checker and a runtime for its programs.
#[derive(Clone, Debug, Default)]
pub struct Implementation<P, C, R> {
    /// Loads sources.
    pub parser: P,
    /// Checks sources.
    pub checker: C,
    /// Runs loaded programs.
    pub runtime: R,
}

impl Implementation<NoParser, NoChecker, NoRuntime> {
    /// The implementation with nothing implemented: every item is pending.
    #[must_use]
    pub const fn pending() -> Self {
        Self { parser: NoParser, checker: NoChecker, runtime: NoRuntime }
    }
}
