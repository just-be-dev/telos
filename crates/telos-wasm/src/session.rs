//! The host API as JSON messages: one [`Session`] per module instance holds the
//! loaded programs and live executions by handle and answers each operation of the
//! ABI (see the crate docs for the table).
//!
//! The session runs natively too: tests drive it directly and compare the answers
//! with the Wasm build's byte for byte.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use telos::{CallError, Cancel, Execution, HostValue, LoadError, Outstanding, Progress, Token};
use telos_check::{DeclKind, Status};
use telos_core::{Code, Diagnostic, Phase, Source};
use telos_runtime::Limits;
use telos_syntax::ast::{Alternative, Decl, ErrorSetDecl, ImplKind, TypeBody, TypeDecl};

use crate::encode::{diagnostic_json, read_value, read_values, value_json};
use crate::json::{self, Json};

/// A request that is not well-formed: not UTF-8, not JSON, a missing or ill-typed
/// field, an unknown operation, a malformed token.
pub const MALFORMED_REQUEST: Code = Code::new("malformed-request");
/// A program or execution handle that this session never issued or already dropped.
pub const UNKNOWN_HANDLE: Code = Code::new("unknown-handle");

/// The default name of a loaded source, in rendered diagnostics.
const DEFAULT_NAME: &str = "<input>";

struct Loaded {
    program: telos::Program,
    source: Source,
}

struct Live {
    execution: Execution,
    /// The program's source, to locate runtime diagnostics.
    source: Source,
}

/// Loaded programs and live executions, by handle. Handles count up from 1 and are
/// never reused, so a dropped handle stays unknown.
#[derive(Default)]
pub struct Session {
    programs: BTreeMap<u32, Loaded>,
    executions: BTreeMap<u32, Live>,
    next_program: u32,
    next_execution: u32,
}

/// A failed operation: its kind (`syntax`, `check`, `runtime` or `host`, the phase of
/// the deciding diagnostic), the façade's reason and every diagnostic.
struct Failure {
    reason: &'static str,
    limitation: bool,
    diagnostics: Vec<Diagnostic>,
    /// The diagnostic that decided the failure, if not the first.
    deciding: Option<Diagnostic>,
    /// The source the diagnostics are about, to locate them.
    source: Option<Source>,
}

impl Failure {
    fn host(code: Code, message: impl Into<String>) -> Self {
        Self {
            reason: "host",
            limitation: false,
            diagnostics: vec![Diagnostic::error(Phase::Host, code, message)],
            deciding: None,
            source: None,
        }
    }

    fn malformed(message: impl Into<String>) -> Self {
        Self::host(MALFORMED_REQUEST, message)
    }

    fn call(e: CallError) -> Self {
        let reason = match &e {
            CallError::Host(_) => "host",
            CallError::Failed(_) => "failed",
            CallError::Unsupported(_) => "unsupported",
        };
        let limitation = matches!(e, CallError::Unsupported(_));
        Self {
            reason,
            limitation,
            diagnostics: vec![e.diagnostic().clone()],
            deciding: None,
            source: None,
        }
    }

    fn load(e: LoadError, source: Source) -> Self {
        let limitation = e.is_limitation();
        let deciding = e.diagnostic().cloned();
        let (reason, diagnostics) = match e {
            LoadError::Syntax(d) => ("syntax", vec![d]),
            LoadError::Rejected(r) => ("rejected", r.diagnostics),
            LoadError::Incomplete { report, .. } => ("incomplete", report.diagnostics),
            LoadError::Runtime(d) => ("runtime", vec![d]),
            LoadError::Unsupported(d) => ("unsupported", vec![d]),
        };
        Self { reason, limitation, diagnostics, deciding, source: Some(source) }
    }

    /// The same failure about `source`.
    fn at(mut self, source: &Source) -> Box<Self> {
        self.source = Some(source.clone());
        Box::new(self)
    }

    fn json(&self) -> Json {
        let source = self.source.as_ref();
        let first = self.deciding.as_ref().or_else(|| self.diagnostics.first());
        let mut fields = vec![
            ("kind".to_owned(), Json::str(first.map_or("host", |d| d.phase.as_str()))),
            ("reason".to_owned(), Json::str(self.reason)),
            ("limitation".to_owned(), Json::Bool(self.limitation)),
        ];
        if let Some(d) = first {
            fields.push(("code".to_owned(), Json::str(d.code.as_str())));
            fields.push(("message".to_owned(), Json::str(d.message.clone())));
            if let Some((line, col)) = source.and_then(|s| d.js_location(s)) {
                fields.push((
                    "loc".to_owned(),
                    Json::object([
                        ("line", Json::uint(u64::from(line))),
                        ("col", Json::uint(u64::from(col))),
                    ]),
                ));
            }
        }
        fields.push((
            "diagnostics".to_owned(),
            Json::Array(self.diagnostics.iter().map(|d| diagnostic_json(d, source)).collect()),
        ));
        Json::Object(fields)
    }
}

type Fail = Box<Failure>;
type Answer = Result<Json, Fail>;

fn fail<T>(f: Failure) -> Result<T, Fail> {
    Err(Box::new(f))
}

impl Session {
    /// An empty session.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Answer the operation `op` with the JSON request `input`: `{"ok": ...}` or
    /// `{"error": ...}` (see the crate docs). Never panics on any input.
    pub fn handle(&mut self, op: &str, input: &[u8]) -> String {
        let answer = match std::str::from_utf8(input) {
            Err(e) => fail(Failure::malformed(format!(
                "The request is not UTF-8 (byte {})",
                e.valid_up_to()
            ))),
            Ok(text) => match json::parse(text) {
                Err(e) => fail(Failure::malformed(format!(
                    "The request is not JSON: {} at byte {}",
                    e.message, e.offset
                ))),
                Ok(request @ Json::Object(_)) => self.dispatch(op, &request),
                Ok(_) => fail(Failure::malformed("The request must be a JSON object")),
            },
        };
        match answer {
            Ok(ok) => Json::object([("ok", ok)]).encode(),
            Err(failure) => Json::object([("error", failure.json())]).encode(),
        }
    }

    /// The number of live programs and executions (for leak checks).
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        (self.programs.len(), self.executions.len())
    }

    fn dispatch(&mut self, op: &str, request: &Json) -> Answer {
        match op {
            "load" => self.load(request),
            "check" => check(request),
            "outline" => outline(request),
            "signature" => self.signature(request),
            "call" => self.call(request),
            "start" => self.start(request),
            "step" => self.step(request),
            "pending" => self.pending(request),
            "outstanding" => self.outstanding(request),
            "complete" => self.complete(request),
            "complete_together" => self.complete_together(request),
            "cancel" => self.cancel(request),
            "abandon" => {
                let (_, live) = self.live(request)?;
                let abandoned = !live.execution.is_ended();
                live.execution.abandon();
                Ok(Json::object([("abandoned", Json::Bool(abandoned))]))
            }
            "drop_program" => {
                let id = handle(request, "program")?;
                Ok(Json::object([("dropped", Json::Bool(self.programs.remove(&id).is_some()))]))
            }
            "drop_execution" => {
                // Dropping an execution that has not ended abandons it, as a lost
                // worker does (§10.4): the releases of its open scopes do not run. The
                // answer says so; a host that wants cleanup cancels and steps first.
                let id = handle(request, "execution")?;
                let removed = self.executions.remove(&id);
                let abandoned = removed.as_ref().is_some_and(|l| !l.execution.is_ended());
                Ok(Json::object([
                    ("dropped", Json::Bool(removed.is_some())),
                    ("abandoned", Json::Bool(abandoned)),
                ]))
            }
            "stats" => Ok(Json::object([
                ("programs", Json::uint(self.programs.len() as u64)),
                ("executions", Json::uint(self.executions.len() as u64)),
            ])),
            _ => fail(Failure::malformed(format!("Unknown operation {op:?}"))),
        }
    }

    fn load(&mut self, request: &Json) -> Answer {
        let source = source_of(request)?;
        let program = match telos::load(&source) {
            Ok(p) => p,
            Err(e) => return Err(Box::new(Failure::load(e, source))),
        };
        let report = program.report();
        let warnings: Vec<Json> =
            report.diagnostics.iter().map(|d| diagnostic_json(d, Some(&source))).collect();
        let functions = report
            .signatures
            .iter()
            .filter(|(_, s)| s.kind == DeclKind::Function)
            .map(|(name, _)| name.as_str());
        self.next_program += 1;
        let id = self.next_program;
        let answer = Json::object([
            ("program", Json::uint(u64::from(id))),
            ("effects", Json::strings(program.effects())),
            ("functions", Json::strings(functions)),
            ("diagnostics", Json::Array(warnings)),
        ]);
        self.programs.insert(id, Loaded { program, source });
        Ok(answer)
    }

    fn program(&self, request: &Json) -> Result<&Loaded, Fail> {
        let id = handle(request, "program")?;
        self.programs.get(&id).map_or_else(
            || {
                fail(Failure::host(
                    UNKNOWN_HANDLE,
                    format!("No program {id}; it was disposed or never loaded"),
                ))
            },
            Ok,
        )
    }

    fn signature(&self, request: &Json) -> Answer {
        let loaded = self.program(request)?;
        let entry = string_field(request, "entry")?;
        let sig =
            loaded.program.signature(entry).map_err(|e| Failure::call(e).at(&loaded.source))?;
        Ok(Json::object([
            ("params", Json::strings(sig.params.iter().map(String::as_str))),
            ("requirements", Json::strings(sig.requirements.iter().map(String::as_str))),
        ]))
    }

    fn call(&self, request: &Json) -> Answer {
        let loaded = self.program(request)?;
        let entry = string_field(request, "entry")?;
        let args = args_of(request)?;
        let value =
            loaded.program.call(entry, &args).map_err(|e| Failure::call(e).at(&loaded.source))?;
        Ok(Json::object([("value", value_json(&value))]))
    }

    fn start(&mut self, request: &Json) -> Answer {
        let loaded = self.program(request)?;
        let entry = string_field(request, "entry")?;
        let args = args_of(request)?;
        let capabilities = match request.get("capabilities") {
            None => Vec::new(),
            Some(Json::Array(items)) => items
                .iter()
                .map(|c| match c {
                    Json::String(s) => Ok(s.as_str()),
                    _ => fail(Failure::malformed("capabilities must be an array of strings")),
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return fail(Failure::malformed("capabilities must be an array of strings")),
        };
        let limits = limits_of(request)?;
        let execution = loaded
            .program
            .start_with(entry, &args, &capabilities, limits)
            .map_err(|e| Failure::call(e).at(&loaded.source))?;
        let source = loaded.source.clone();
        self.next_execution += 1;
        let id = self.next_execution;
        self.executions.insert(id, Live { execution, source });
        Ok(Json::object([("execution", Json::uint(u64::from(id)))]))
    }

    fn live(&mut self, request: &Json) -> Result<(u32, &mut Live), Fail> {
        let id = handle(request, "execution")?;
        match self.executions.get_mut(&id) {
            Some(live) => Ok((id, live)),
            None => fail(unknown_execution(id)),
        }
    }

    fn step(&mut self, request: &Json) -> Answer {
        let budget = match request.get("budget") {
            None => u64::MAX,
            Some(Json::Number(n) | Json::String(n)) => n.parse::<u64>().or_else(|_| {
                fail(Failure::malformed("budget must be an integer from 0 to 2^64-1"))
            })?,
            Some(_) => {
                return fail(Failure::malformed("budget must be a number or a decimal string"));
            }
        };
        let (id, live) = self.live(request)?;
        let mut fields = match live.execution.step(budget) {
            Ok(Progress::Done(v)) => {
                fields([("status", Json::str("done")), ("value", value_json(&v))])
            }
            Ok(Progress::Paused) => fields([("status", Json::str("paused"))]),
            Ok(Progress::Cancelled) => fields([("status", Json::str("cancelled"))]),
            Ok(Progress::Suspended(s)) => {
                // The task that asked: the outstanding request with this token.
                let task = live
                    .execution
                    .outstanding()
                    .into_iter()
                    .find(|o| o.suspension.token == s.token)
                    .map_or_else(|| "0".to_owned(), |o| o.task);
                suspended_fields(id, &Outstanding { task, suspension: s })
            }
            Err(e) => return Err(Failure::call(e).at(&live.source)),
        };
        push_withdrawn(id, &mut live.execution, &mut fields);
        Ok(Json::Object(fields))
    }

    /// The first outstanding request (the only one before the run forks tasks).
    fn pending(&mut self, request: &Json) -> Answer {
        let (id, live) = self.live(request)?;
        let suspension = match live.execution.outstanding().first() {
            Some(o) => Json::Object(suspended_fields(id, o)),
            None => Json::Null,
        };
        Ok(Json::object([("suspension", suspension)]))
    }

    /// Every request the run waits on, in issue order (§9.3, provisional): once it
    /// forked, several tasks may wait at once and the host answers them in any order.
    fn outstanding(&mut self, request: &Json) -> Answer {
        let (id, live) = self.live(request)?;
        let requests =
            live.execution.outstanding().iter().map(|o| outstanding_json(id, o)).collect();
        Ok(Json::object([("requests", Json::Array(requests))]))
    }

    /// The execution `request.execution` and the façade token `request.token` names
    /// (`"<execution>:<index>"`, the façade's issue index). The façade refuses a
    /// consumed token and one never issued; one of another execution is refused here,
    /// in its words.
    fn resolve(&self, request: &Json) -> Result<(u32, Token), Fail> {
        let id = handle(request, "execution")?;
        let Some(live) = self.executions.get(&id) else {
            return fail(unknown_execution(id));
        };
        let token = token_of(id, live, string_field(request, "token")?)?;
        Ok((id, token))
    }

    fn complete(&mut self, request: &Json) -> Answer {
        let answer = match request.get("answer") {
            Some(v) => read_value(v).or_else(|m| fail(Failure::malformed(m)))?,
            None => return fail(Failure::malformed("complete needs an answer")),
        };
        let (id, token) = self.resolve(request)?;
        let Some(live) = self.executions.get_mut(&id) else {
            return fail(unknown_execution(id));
        };
        live.execution.complete(token, &answer).map_err(|e| Failure::call(e).at(&live.source))?;
        // An answer that settles a choice (§9.5) withdraws its other alternatives.
        let mut fields = Vec::new();
        push_withdrawn(id, &mut live.execution, &mut fields);
        Ok(Json::Object(fields))
    }

    /// Answer several requests in one scheduler check (§9.5.2 rule 2, provisional):
    /// alternatives that became ready together. Among answers to leaves of one
    /// `Wait`, the first in depth-first list order wins and the others are withdrawn;
    /// answers to different requests are all delivered. Every entry is checked
    /// first, so a refused batch leaves every request outstanding.
    fn complete_together(&mut self, request: &Json) -> Answer {
        const SHAPE: &str = "answers must be an array of {token, answer}";
        let id = handle(request, "execution")?;
        let Some(live) = self.executions.get_mut(&id) else {
            return fail(unknown_execution(id));
        };
        let Some(Json::Array(items)) = request.get("answers") else {
            return fail(Failure::malformed(SHAPE));
        };
        let mut answers = Vec::with_capacity(items.len());
        for item in items {
            let (Some(Json::String(text)), Some(answer)) = (item.get("token"), item.get("answer"))
            else {
                return fail(Failure::malformed(SHAPE));
            };
            let token = token_of(id, live, text)?;
            let answer = read_value(answer).or_else(|m| fail(Failure::malformed(m)))?;
            answers.push((token, answer));
        }
        let delivered = live
            .execution
            .complete_together(&answers)
            .map_err(|e| Failure::call(e).at(&live.source))?;
        let delivered = delivered.iter().map(|t| Json::str(token_text(id, *t))).collect();
        let mut fields = fields([("delivered", Json::Array(delivered))]);
        push_withdrawn(id, &mut live.execution, &mut fields);
        Ok(Json::Object(fields))
    }

    /// Start a cancellation without stepping (spec §10, "Cancel"): the host then
    /// steps the run until `cancelled`, answering the requests its releases make, so
    /// a budget bounds cleanup as it bounds the run.
    fn cancel(&mut self, request: &Json) -> Answer {
        let (id, token) = self.resolve(request)?;
        let Some(live) = self.executions.get_mut(&id) else {
            return fail(unknown_execution(id));
        };
        let cancel =
            live.execution.begin_cancel(token).map_err(|e| Failure::call(e).at(&live.source))?;
        let status = match cancel {
            Cancel::Unwinding => "unwinding",
            Cancel::Deferred => "deferred",
        };
        Ok(Json::object([("cancel", Json::str(status))]))
    }
}

fn unknown_execution(id: u32) -> Failure {
    Failure::host(UNKNOWN_HANDLE, format!("No execution {id}; it was disposed or never started"))
}

fn fields<const N: usize>(pairs: [(&str, Json); N]) -> Vec<(String, Json)> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn token_text(id: u32, token: Token) -> String {
    format!("{id}:{}", token.index())
}

/// The token `text` names in execution `id`.
fn token_of(id: u32, live: &Live, text: &str) -> Result<Token, Fail> {
    let parsed = text
        .split_once(':')
        .and_then(|(e, i)| Some((e.parse::<u32>().ok()?, i.parse::<u64>().ok()?)));
    let Some((execution, index)) = parsed else {
        return fail(Failure::malformed(format!("Malformed token {text:?}")));
    };
    if execution != id {
        // Worded and located as the façade's own refusals.
        let message = "This token belongs to another execution";
        return Err(Failure::host(telos_runtime::codes::HOST_CALL, message).at(&live.source));
    }
    Ok(live.execution.token(index))
}

/// `{token, task, request: {effect, op, args}}`: a request a task waits on.
fn outstanding_fields(id: u32, o: &Outstanding) -> Vec<(String, Json)> {
    let s = &o.suspension;
    fields([
        ("token", Json::str(token_text(id, s.token))),
        ("task", Json::str(o.task.clone())),
        (
            "request",
            Json::object([
                ("effect", Json::str(s.request.effect.clone())),
                ("op", Json::str(s.request.op.clone())),
                ("args", Json::Array(s.request.args.iter().map(value_json).collect())),
            ]),
        ),
    ])
}

fn outstanding_json(id: u32, o: &Outstanding) -> Json {
    Json::Object(outstanding_fields(id, o))
}

/// A `suspended` step: `{status, token, task, request}`.
fn suspended_fields(id: u32, o: &Outstanding) -> Vec<(String, Json)> {
    let mut out = fields([("status", Json::str("suspended"))]);
    out.extend(outstanding_fields(id, o));
    out
}

/// Add `withdrawn: [{token, task, request}]` when the runtime withdrew requests
/// (their task was cancelled, or a choice they were alternatives of settled): the
/// host stops serving them, and their tokens are consumed.
fn push_withdrawn(id: u32, execution: &mut Execution, out: &mut Vec<(String, Json)>) {
    let withdrawn = execution.take_withdrawn();
    if !withdrawn.is_empty() {
        let items = withdrawn.iter().map(|o| outstanding_json(id, o)).collect();
        out.push(("withdrawn".to_owned(), Json::Array(items)));
    }
}

fn check(request: &Json) -> Answer {
    let source = source_of(request)?;
    let (status, diagnostics, types) = match telos_syntax::parse(&source) {
        Err(d) => (Status::Rejected, vec![d], Json::Object(Vec::new())),
        Ok(mut program) => {
            // As `load` and `telos check`: `File.open` is checked as its lowering.
            telos_syntax::library::link(&mut program);
            let report = telos_check::check(&program);
            let types = Json::Object(
                report.types.iter().map(|(k, v)| (k.clone(), Json::str(v.clone()))).collect(),
            );
            (report.status, report.diagnostics, types)
        }
    };
    Ok(Json::object([
        ("status", Json::str(status.as_str())),
        (
            "diagnostics",
            Json::Array(diagnostics.iter().map(|d| diagnostic_json(d, Some(&source))).collect()),
        ),
        ("types", types),
    ]))
}

/// The declarations of `source` as written, without checking or loading it: what a
/// REPL needs to split one input into definitions. A syntax error is a `syntax`
/// failure, located like `load`'s.
fn outline(request: &Json) -> Answer {
    let source = source_of(request)?;
    let program = match telos_syntax::parse(&source) {
        Ok(p) => p,
        Err(d) => {
            return fail(Failure {
                reason: "syntax",
                limitation: false,
                diagnostics: vec![d],
                deciding: None,
                source: Some(source),
            });
        }
    };
    // A grouped error set (`error G { A B }`, §8.5) declares its member errors: they
    // are listed under the group (`errors`), which is one declaration as written.
    let groups: Vec<(u32, u32)> = program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::ErrorSet(set) if set.grouped => Some((set.span.start, set.span.end)),
            _ => None,
        })
        .collect();
    let mut written: Vec<&Decl> = program
        .decls
        .iter()
        .filter(|d| {
            let s = d.span();
            !matches!(d, Decl::Error(_)) || !groups.iter().any(|&(a, b)| a <= s.start && s.end <= b)
        })
        .collect();
    written.sort_by_key(|d| d.span().start);
    let decls = written.into_iter().map(|decl| {
        let kind = match decl {
            Decl::Effect(_) => "effect",
            Decl::Error(_) => "error",
            Decl::ErrorSet(_) => "errorset",
            Decl::Impl(_) => "impl",
            Decl::Fn(_) => "fn",
            Decl::Machine(_) => "machine",
            Decl::Type(_) => "type",
        };
        let span = decl.span();
        let start = source.position(span.start);
        let end = source.position(span.end);
        let mut out = Json::object([
            ("kind", Json::str(kind)),
            ("name", Json::str(outline_name(decl, &source))),
            (
                "span",
                Json::object([
                    ("start", Json::uint(u64::from(span.start))),
                    ("end", Json::uint(u64::from(span.end))),
                ]),
            ),
            ("line", Json::uint(u64::from(start.line))),
            ("col", Json::uint(u64::from(start.utf16_column))),
            ("endLine", Json::uint(u64::from(end.line))),
            (
                "range",
                Json::object([
                    ("from", Json::uint(u64::from(start.utf16_offset))),
                    ("to", Json::uint(u64::from(end.utf16_offset))),
                ]),
            ),
        ]);
        // Generic declarations (spec §5.6, §6.1.7): their type parameters as written;
        // an `impl` also says its form and the effect it implements.
        if let Json::Object(fields) = &mut out {
            let type_params = match decl {
                Decl::Fn(d) => d.type_params.as_slice(),
                Decl::Effect(d) => d.type_params.as_slice(),
                Decl::Type(d) => d.params.as_slice(),
                Decl::Impl(d) => d.type_params.as_slice(),
                Decl::Error(_) | Decl::ErrorSet(_) | Decl::Machine(_) => &[],
            };
            if !type_params.is_empty() {
                let names = type_params.iter().map(|p| p.name.as_str());
                fields.push(("typeParams".to_owned(), Json::strings(names)));
            }
            if let Decl::Impl(d) = decl {
                let form = match d.kind {
                    ImplKind::Named => "named",
                    ImplKind::Canonical => "canonical",
                    ImplKind::Expression => "expression",
                };
                fields.push(("form".to_owned(), Json::str(form)));
                fields.push(("effect".to_owned(), Json::str(d.effect.name.clone())));
            }
        }
        // A tagged union's own constructors (not those it spreads in, which belong to
        // the union that declares them, spec §2.3.3) with their field counts: what a
        // host needs to build its values.
        if let (Decl::Type(TypeDecl { body: TypeBody::Union(alts), .. }), Json::Object(fields)) =
            (decl, &mut out)
        {
            let ctors = alts.iter().filter_map(|alt| match alt {
                Alternative::Ctor { name, fields, .. } => Some(Json::object([
                    ("name", Json::str(name.name.clone())),
                    ("arity", Json::uint(fields.len() as u64)),
                ])),
                Alternative::Spread(_) => None,
            });
            fields.push(("ctors".to_owned(), Json::Array(ctors.collect())));
        }
        // A named error set: its members as written (`..Set` spreads another set), and
        // for the grouped form the errors it declares with their field counts.
        if let (Decl::ErrorSet(ErrorSetDecl { members, grouped, span, .. }), Json::Object(fields)) =
            (decl, &mut out)
        {
            let listed = members.iter().map(|m| {
                Json::object([
                    ("name", Json::str(m.name.name.clone())),
                    ("spread", Json::Bool(m.spread)),
                ])
            });
            fields.push(("members".to_owned(), Json::Array(listed.collect())));
            if *grouped {
                let declared = program.decls.iter().filter_map(|d| match d {
                    Decl::Error(e) if span.start <= e.span.start && e.span.end <= span.end => {
                        Some(Json::object([
                            ("name", Json::str(e.name.name.clone())),
                            ("arity", Json::uint(e.fields.len() as u64)),
                        ]))
                    }
                    _ => None,
                });
                fields.push(("errors".to_owned(), Json::Array(declared.collect())));
            }
        }
        out
    });
    Ok(Json::object([("decls", Json::Array(decls.collect()))]))
}

/// The name `outline` reports for `decl`. A canonical implementation (spec §5.6)
/// has no name: its made-up one depends on its offset, so it is named by what
/// identifies it, the effect and the arguments as written (whitespace collapsed),
/// `impl Show<List<T>>`, which stays the same wherever the declaration moves.
fn outline_name(decl: &Decl, source: &Source) -> String {
    match decl {
        Decl::Impl(d) if d.kind == ImplKind::Canonical => {
            let args: Vec<String> = d
                .effect_args
                .iter()
                .map(|t| {
                    let text = source.slice(t.span).unwrap_or_default();
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                })
                .collect();
            if args.is_empty() {
                format!("impl {}", d.effect.name)
            } else {
                format!("impl {}<{}>", d.effect.name, args.join(", "))
            }
        }
        _ => decl.name().name.clone(),
    }
}

fn string_field<'a>(request: &'a Json, key: &str) -> Result<&'a str, Fail> {
    match request.get(key) {
        Some(Json::String(s)) => Ok(s),
        _ => fail(Failure::malformed(format!("{key} must be a string"))),
    }
}

fn handle(request: &Json, key: &str) -> Result<u32, Fail> {
    match request.get(key) {
        Some(Json::Number(n)) => n.parse::<u32>().or_else(|_| {
            fail(Failure::malformed(format!("{key} must be a handle (a positive integer)")))
        }),
        _ => fail(Failure::malformed(format!("{key} must be a handle (a positive integer)"))),
    }
}

fn source_of(request: &Json) -> Result<Source, Fail> {
    let text = string_field(request, "source")?;
    let name = match request.get("name") {
        None => DEFAULT_NAME,
        Some(Json::String(n)) => n,
        Some(_) => return fail(Failure::malformed("name must be a string")),
    };
    Source::new(name, text).or_else(|e| fail(Failure::malformed(e.to_string())))
}

fn args_of(request: &Json) -> Result<Vec<HostValue>, Fail> {
    match request.get("args") {
        None => Ok(Vec::new()),
        Some(args) => read_values(args, "args").or_else(|m| fail(Failure::malformed(m))),
    }
}

fn limits_of(request: &Json) -> Result<Limits, Fail> {
    let mut limits = Limits::default();
    match request.get("limits") {
        None => {}
        Some(Json::Object(fields)) => {
            for (key, value) in fields {
                let n = match value {
                    Json::Number(n) => n.parse::<usize>().ok(),
                    _ => None,
                };
                let Some(n) = n else {
                    return fail(Failure::malformed(format!(
                        "limits.{key} must be a non-negative integer"
                    )));
                };
                match key.as_str() {
                    "maxFrames" => limits.max_frames = n,
                    "maxScopes" => limits.max_scopes = n,
                    "maxListItems" => limits.max_list_items = n,
                    _ => return fail(Failure::malformed(format!("Unknown limit {key:?}"))),
                }
            }
        }
        Some(_) => return fail(Failure::malformed("limits must be an object")),
    }
    Ok(limits)
}
