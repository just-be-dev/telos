//! The host API as JSON messages: one [`Session`] per module instance holds the
//! loaded programs and live executions by handle and answers each operation of the
//! ABI (see the crate docs for the table).
//!
//! The session runs natively too: tests drive it directly and compare the answers
//! with the Wasm build's byte for byte.

#![forbid(unsafe_code)]

#[cfg(feature = "compiler")]
mod compile;

use std::collections::BTreeMap;
use std::ops::Deref;

use telos_core::{Code, Diagnostic, Phase};
use telos_embed::{
    CallError, Cancel, Execution, HostValue, LoadError, Outstanding, Progress, Token,
};
use telos_runtime::Limits;

use crate::encode::{Located, located_json, read_value, read_values, value_json};
use crate::json::{self, Json};

/// A request that is not well-formed: not UTF-8, not JSON, a missing or ill-typed
/// field, an unknown operation, a malformed token.
pub const MALFORMED_REQUEST: Code = Code::new("malformed-request");
/// A program or execution handle that this session never issued or already dropped.
pub const UNKNOWN_HANDLE: Code = Code::new("unknown-handle");
/// Bytes `load_artifact` refused before the runtime saw a program: not an artifact,
/// another format version, damaged, over a limit, or not checked (the code `telos run`
/// prints as `error[artifact]`).
pub const INVALID_ARTIFACT: Code = Code::new("artifact");

/// A host answer to a module graph's request that does not fit it: an unknown or
/// repeated ticket, or the wrong kind of answer.
pub const BAD_MODULE_ANSWER: Code = Code::new("bad-module-answer");

/// A loaded program: from source, with the checker's report (the compiler build), or
/// from a trusted artifact. Both run on [`telos_embed::Program`], so every operation
/// after the load is the same code for both.
enum Held {
    #[cfg(feature = "compiler")]
    Source(Box<telos::Program>),
    Artifact(telos_embed::Program),
}

impl Deref for Held {
    type Target = telos_embed::Program;

    fn deref(&self) -> &telos_embed::Program {
        match self {
            #[cfg(feature = "compiler")]
            Self::Source(program) => program.runtime(),
            Self::Artifact(program) => program,
        }
    }
}

struct Loaded {
    program: Held,
    /// The program's source (or module graph), to locate diagnostics. `None` for an
    /// artifact, which has no source text: its diagnostics keep their spans unlocated.
    located: Option<Located>,
}

struct Live {
    execution: Execution,
    /// The program's source (or module graph), to locate runtime diagnostics.
    located: Option<Located>,
}

/// Loaded programs and live executions, by handle. Handles count up from 1 and are
/// never reused, so a dropped handle stays unknown.
#[derive(Default)]
pub struct Session {
    programs: BTreeMap<u32, Loaded>,
    executions: BTreeMap<u32, Live>,
    #[cfg(feature = "compiler")]
    graphs: BTreeMap<u32, telos_modules::ModuleGraph>,
    next_program: u32,
    next_execution: u32,
    #[cfg(feature = "compiler")]
    next_graph: u32,
}

/// A failed operation: its kind (`syntax`, `check`, `runtime` or `host`, the phase of
/// the deciding diagnostic), the façade's reason and every diagnostic.
struct Failure {
    reason: &'static str,
    limitation: bool,
    diagnostics: Vec<Diagnostic>,
    /// The diagnostic that decided the failure, if not the first.
    deciding: Option<Diagnostic>,
    /// The source (or module graph) the diagnostics are about, to locate them.
    source: Option<Located>,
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

    /// A refused artifact: bytes the decoder refused or an unchecked program are
    /// `artifact`; the runtime's own refusals are as for a source `load`.
    fn artifact(e: LoadError) -> Self {
        let (reason, limitation, diagnostic) = match e {
            LoadError::Runtime(d) => ("runtime", false, d),
            LoadError::Unsupported(d) => ("unsupported", true, d),
            e @ (LoadError::Artifact(_) | LoadError::Unchecked) => (
                "artifact",
                false,
                Diagnostic::error(Phase::Runtime, INVALID_ARTIFACT, e.to_string()),
            ),
        };
        Self { reason, limitation, diagnostics: vec![diagnostic], deciding: None, source: None }
    }

    /// The same failure about `source` (`None`: an artifact's program, which has no
    /// source to locate it in).
    fn at(mut self, source: Option<&Located>) -> Box<Self> {
        self.source = source.cloned();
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
            let message = source.map_or_else(|| d.message.clone(), |l| l.message(d));
            fields.push(("message".to_owned(), Json::str(message)));
            let place = d.span.zip(source).and_then(|(span, l)| Some((l.locate(span)?, l)));
            if let Some(((module, span), located)) = place {
                let p = module.position(span.start);
                let (line, col) = (p.line, p.utf16_column);
                if located.names_origin() {
                    fields.push(("origin".to_owned(), Json::str(module.name())));
                }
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
            Json::Array(self.diagnostics.iter().map(|d| located_json(d, source)).collect()),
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
    ///
    /// `load_artifact` is the one operation whose request is not JSON: `input` is the
    /// artifact's bytes.
    pub fn handle(&mut self, op: &str, input: &[u8]) -> String {
        let answer =
            if op == "load_artifact" { self.load_artifact(input) } else { self.request(op, input) };
        match answer {
            Ok(ok) => Json::object([("ok", ok)]).encode(),
            Err(failure) => Json::object([("error", failure.json())]).encode(),
        }
    }

    /// Parse the JSON request `input` and dispatch it.
    fn request(&mut self, op: &str, input: &[u8]) -> Answer {
        match std::str::from_utf8(input) {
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
        }
    }

    /// Load trusted artifact `bytes` (`telos compile`) with
    /// [`telos_embed::Program::load`]: no parser, no checker. The answer has the
    /// fields of `load`'s; an artifact has no warnings, so `diagnostics` is empty.
    fn load_artifact(&mut self, bytes: &[u8]) -> Answer {
        let program =
            telos_embed::Program::load(bytes).map_err(|e| Box::new(Failure::artifact(e)))?;
        let functions = program.entries().into_iter().map(str::to_owned).collect();
        Ok(Json::Object(self.keep(Held::Artifact(program), None, functions, Vec::new())))
    }

    /// Keep a loaded program; the fields of its `load` answer.
    fn keep(
        &mut self,
        program: Held,
        located: Option<Located>,
        functions: Vec<String>,
        warnings: Vec<Json>,
    ) -> Vec<(String, Json)> {
        self.next_program += 1;
        let id = self.next_program;
        let answer = fields([
            ("program", Json::uint(u64::from(id))),
            ("effects", Json::strings(program.effects())),
            ("functions", Json::strings(functions.iter().map(String::as_str))),
            ("diagnostics", Json::Array(warnings)),
        ]);
        self.programs.insert(id, Loaded { program, located });
        answer
    }

    /// The number of live programs and executions (for leak checks).
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        (self.programs.len(), self.executions.len())
    }

    fn dispatch(&mut self, op: &str, request: &Json) -> Answer {
        #[cfg(feature = "compiler")]
        if let Some(answer) = self.dispatch_compiler(op, request) {
            return answer;
        }
        match op {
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
                ("graphs", Json::uint(self.graph_count() as u64)),
            ])),
            _ => fail(Failure::malformed(format!("Unknown operation {op:?}"))),
        }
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
        let sig = loaded
            .program
            .signature(entry)
            .map_err(|e| Failure::call(e).at(loaded.located.as_ref()))?;
        Ok(Json::object([
            ("params", Json::strings(sig.params.iter().map(String::as_str))),
            ("requirements", Json::strings(sig.requirements.iter().map(String::as_str))),
        ]))
    }

    fn call(&self, request: &Json) -> Answer {
        let loaded = self.program(request)?;
        let entry = string_field(request, "entry")?;
        let args = args_of(request)?;
        let value = loaded
            .program
            .call(entry, &args)
            .map_err(|e| Failure::call(e).at(loaded.located.as_ref()))?;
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
            .map_err(|e| Failure::call(e).at(loaded.located.as_ref()))?;
        let located = loaded.located.clone();
        self.next_execution += 1;
        let id = self.next_execution;
        self.executions.insert(id, Live { execution, located });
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
            Err(e) => return Err(Failure::call(e).at(live.located.as_ref())),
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
        live.execution
            .complete(token, &answer)
            .map_err(|e| Failure::call(e).at(live.located.as_ref()))?;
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
            .map_err(|e| Failure::call(e).at(live.located.as_ref()))?;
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
        let cancel = live
            .execution
            .begin_cancel(token)
            .map_err(|e| Failure::call(e).at(live.located.as_ref()))?;
        let status = match cancel {
            Cancel::Unwinding => "unwinding",
            Cancel::Deferred => "deferred",
        };
        Ok(Json::object([("cancel", Json::str(status))]))
    }
}

impl Session {
    /// Module graphs being loaded (none in the runtime-only build).
    #[cfg(feature = "compiler")]
    fn graph_count(&self) -> usize {
        self.graphs.len()
    }

    /// Module graphs being loaded (none in the runtime-only build).
    #[cfg(not(feature = "compiler"))]
    #[allow(clippy::unused_self, reason = "the compiler build counts its graphs")]
    const fn graph_count(&self) -> usize {
        0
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
        return Err(
            Failure::host(telos_runtime::codes::HOST_CALL, message).at(live.located.as_ref())
        );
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
