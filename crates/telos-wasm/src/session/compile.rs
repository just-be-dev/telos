//! The compile side of the session (feature `compiler`): loading source and module
//! graphs through the checker, `check`, `outline`, the bundled standard library and
//! host contracts. What runs a program once it is loaded is in the parent module and
//! shared with the runtime-only build.

use std::collections::BTreeMap;
use std::rc::Rc;

use telos::LoadError;
use telos_check::{DeclKind, Status};
use telos_core::Source;
use telos_modules::{AnswerError, Limits as GraphLimits, ModuleGraph, ModuleId, Request, Ticket};
use telos_syntax::ast::{Alternative, Decl, ErrorSetDecl, ImplKind, TypeBody, TypeDecl};

use super::{
    Answer, BAD_MODULE_ANSWER, Fail, Failure, Held, Session, UNKNOWN_HANDLE, fail, fields, handle,
    string_field,
};
use crate::encode::{Located, located_json};
use crate::json::Json;

/// The default name of a loaded source, in rendered diagnostics.
const DEFAULT_NAME: &str = "<input>";

impl Failure {
    fn load(e: LoadError, source: Located) -> Self {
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
}

impl Session {
    /// The compile side's operations; `None` for any other operation.
    pub(super) fn dispatch_compiler(&mut self, op: &str, request: &Json) -> Option<Answer> {
        Some(match op {
            "load" => self.load(request),
            "check" => check(request),
            "outline" => outline(request),
            "std" => Ok(standard_library()),
            "contract" => self.contract(request),
            "graph_begin" => self.graph_begin(request),
            "graph_answer" => self.graph_answer(request),
            "graph_link" => self.graph_link(request),
            "graph_drop" => handle(request, "graph").map(|id| {
                Json::object([("dropped", Json::Bool(self.graphs.remove(&id).is_some()))])
            }),
            _ => return None,
        })
    }

    fn load(&mut self, request: &Json) -> Answer {
        let source = source_of(request)?;
        let program = match telos::load(&source) {
            Ok(p) => p,
            Err(e) => return Err(Box::new(Failure::load(e, Located::One(source)))),
        };
        Ok(Json::Object(self.loaded(program, Located::One(source))))
    }

    /// Keep a `program` loaded from source; the fields of its `load` answer.
    fn loaded(&mut self, program: telos::Program, located: Located) -> Vec<(String, Json)> {
        let report = program.report();
        let warnings: Vec<Json> =
            report.diagnostics.iter().map(|d| located_json(d, Some(&located))).collect();
        let functions = report
            .signatures
            .iter()
            .filter(|(_, s)| s.kind == DeclKind::Function)
            .map(|(name, _)| name.clone())
            .collect();
        self.keep(Held::Source(Box::new(program)), Some(located), functions, warnings)
    }

    // --- module graphs (spec §11.5; docs/module-loading.md) -----------------------

    fn graph_begin(&mut self, request: &Json) -> Answer {
        let entry = string_field(request, "entry")?;
        let mut limits = GraphLimits::default();
        match request.get("maxModules") {
            None => {}
            Some(Json::Number(n)) => {
                limits.max_modules = n.parse::<usize>().or_else(|_| {
                    fail(Failure::malformed("maxModules must be a non-negative integer"))
                })?;
            }
            Some(_) => {
                return fail(Failure::malformed("maxModules must be a non-negative integer"));
            }
        }
        let graph = ModuleGraph::with_limits(entry, limits);
        self.next_graph += 1;
        let id = self.next_graph;
        let pending = pending_json(&graph);
        self.graphs.insert(id, graph);
        Ok(Json::object([("graph", Json::uint(u64::from(id))), ("pending", pending)]))
    }

    fn graph(&mut self, request: &Json) -> Result<(u32, &mut ModuleGraph), Fail> {
        let id = handle(request, "graph")?;
        match self.graphs.get_mut(&id) {
            Some(graph) => Ok((id, graph)),
            None => fail(Failure::host(
                UNKNOWN_HANDLE,
                format!("No module graph {id}; it was linked, dropped or never begun"),
            )),
        }
    }

    /// Apply a batch of answers, all or none: each must name a distinct outstanding
    /// request and be the kind of answer it asks for.
    fn graph_answer(&mut self, request: &Json) -> Answer {
        let Some(Json::Array(items)) = request.get("answers") else {
            return fail(Failure::malformed("answers must be an array"));
        };
        let answers = items.iter().map(module_answer).collect::<Result<Vec<_>, _>>()?;
        let (_, graph) = self.graph(request)?;
        let outstanding: BTreeMap<Ticket, bool> = graph
            .pending()
            .iter()
            .map(|r| (r.ticket(), matches!(r, Request::Resolve { .. })))
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        for (ticket, answer) in &answers {
            let refusal = match outstanding.get(ticket) {
                _ if !seen.insert(*ticket) => {
                    Some(format!("request {} is answered twice", ticket.get()))
                }
                None => Some(AnswerError::UnknownTicket(*ticket).to_string()),
                Some(&resolve) => match answer {
                    ModuleAnswer::Resolved(_) if !resolve => {
                        Some(AnswerError::WrongKind(*ticket).to_string())
                    }
                    ModuleAnswer::Loaded { .. } if resolve => {
                        Some(AnswerError::WrongKind(*ticket).to_string())
                    }
                    _ => None,
                },
            };
            if let Some(message) = refusal {
                return fail(Failure::host(BAD_MODULE_ANSWER, message));
            }
        }
        for (ticket, answer) in answers {
            let applied = match answer {
                ModuleAnswer::Resolved(id) => graph.resolved(ticket, id),
                ModuleAnswer::Loaded { origin, text } => graph.loaded(ticket, origin, text),
                ModuleAnswer::Failed(reason) => graph.failed(ticket, reason),
                ModuleAnswer::Denied(reason) => graph.denied(ticket, reason),
            };
            if let Err(e) = applied {
                // Checked above; a refusal here would be a bug in the check.
                return fail(Failure::host(BAD_MODULE_ANSWER, e.to_string()));
            }
        }
        Ok(Json::object([("pending", pending_json(graph))]))
    }

    /// Link a complete graph and load the program, as `load` does one source. The
    /// graph is consumed whatever the outcome.
    fn graph_link(&mut self, request: &Json) -> Answer {
        let (id, _) = self.graph(request)?;
        let Some(graph) = self.graphs.remove(&id) else { unreachable!("found above") };
        let mut linked = match graph.link() {
            Ok(linked) => linked,
            Err(rejected) => {
                return fail(Failure {
                    reason: "module",
                    limitation: false,
                    diagnostics: rejected.diagnostics,
                    deciding: None,
                    source: Some(Located::Sources(Rc::new(rejected.sources))),
                });
            }
        };
        let decls = std::mem::take(&mut linked.program.decls);
        let modules = Json::strings(linked.modules.iter().map(ModuleId::as_str));
        let Some(entry) = linked.sources.iter().next().map(|(_, s)| s.clone()) else {
            unreachable!("a linked graph has its entry")
        };
        let located = Located::Linked(Rc::new(linked));
        let program = telos_syntax::ast::Program { decls };
        match telos::Program::from_parsed(&entry, program) {
            Ok(program) => {
                let mut answer = self.loaded(program, located);
                answer.push(("modules".to_owned(), modules));
                Ok(Json::Object(answer))
            }
            Err(e) => Err(Box::new(Failure::load(e, located))),
        }
    }

    /// The program's host contract (`telos-contract`): every function of the entry
    /// module, or those `entries` names.
    fn contract(&self, request: &Json) -> Answer {
        let loaded = self.program(request)?;
        let entries = match request.get("entries") {
            None | Some(Json::Null) => None,
            Some(Json::Array(items)) => Some(
                items
                    .iter()
                    .map(|c| match c {
                        Json::String(s) => Ok(s.clone()),
                        _ => fail(Failure::malformed("entries must be an array of strings")),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Some(_) => return fail(Failure::malformed("entries must be an array of strings")),
        };
        // Only a program loaded from source has the checker's report a contract is
        // read from; an artifact does not record it.
        let Held::Source(program) = &loaded.program else {
            let message = "A program loaded from an artifact has no host contract: the artifact does not record the checker's report; read the contract from its source (telos inspect)";
            return Err(Failure::host(telos_runtime::codes::HOST_CALL, message).at(None));
        };
        let origins = match &loaded.located {
            Some(Located::Linked(linked)) => telos_contract::Origins::linked(linked),
            _ => telos_contract::Origins::single("main"),
        };
        let report = program.report();
        match telos_contract::contract(report, &origins, entries.as_deref()) {
            Ok(contract) => Ok(Json::object([("contract", Json::Raw(contract.encode()))])),
            Err(e) => Err(Failure::host(telos_runtime::codes::HOST_CALL, e.to_string())
                .at(loaded.located.as_ref())),
        }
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
    let located = Located::One(source);
    Ok(Json::object([
        ("status", Json::str(status.as_str())),
        (
            "diagnostics",
            Json::Array(diagnostics.iter().map(|d| located_json(d, Some(&located))).collect()),
        ),
        ("types", types),
    ]))
}

/// The declarations of `source` as written, without checking or loading it: what a
/// REPL needs to split one input into definitions. A syntax error is a `syntax`
/// failure, located like `load`'s.
/// The standard library compiled into the module: its version and every module's path
/// and source, the ones `import std/...` loads without asking the host.
fn standard_library() -> Json {
    let modules = telos_modules::STD_MODULES.iter().map(|m| {
        Json::object([
            ("path", Json::String(m.path.to_owned())),
            ("origin", Json::String(m.origin())),
            ("source", Json::String(m.source.to_owned())),
        ])
    });
    Json::object([
        ("version", Json::String(telos_modules::STD_VERSION.to_owned())),
        ("modules", Json::Array(modules.collect())),
    ])
}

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
                source: Some(Located::One(source)),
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

/// One answer of `graph_answer`.
enum ModuleAnswer {
    Resolved(ModuleId),
    Loaded { origin: String, text: String },
    Failed(String),
    Denied(String),
}

fn module_answer(item: &Json) -> Result<(Ticket, ModuleAnswer), Fail> {
    let malformed = || {
        fail(Failure::malformed(
            "each answer is {ticket, module}, {ticket, origin, text}, {ticket, failed} or {ticket, denied}",
        ))
    };
    let ticket = match item.get("ticket") {
        Some(Json::Number(n)) => match n.parse::<u32>() {
            Ok(n) => Ticket::from_u32(n),
            Err(_) => return malformed(),
        },
        _ => return malformed(),
    };
    let field = |key: &str| match item.get(key) {
        Some(Json::String(s)) => Some(Ok(s.clone())),
        Some(_) => Some(Err(())),
        None => None,
    };
    let answer =
        match (field("module"), field("origin"), field("text"), field("failed"), field("denied")) {
            (Some(Ok(id)), None, None, None, None) if !id.is_empty() => {
                ModuleAnswer::Resolved(ModuleId::new(id))
            }
            (None, Some(Ok(origin)), Some(Ok(text)), None, None) => {
                ModuleAnswer::Loaded { origin, text }
            }
            (None, None, None, Some(Ok(reason)), None) => ModuleAnswer::Failed(reason),
            (None, None, None, None, Some(Ok(reason))) => ModuleAnswer::Denied(reason),
            _ => return malformed(),
        };
    Ok((ticket, answer))
}

/// A graph's outstanding requests: `{ticket, kind: "resolve", importer, specifier,
/// at?}` and `{ticket, kind: "load", module}`. `at` locates the import in the
/// importer's own source.
fn pending_json(graph: &ModuleGraph) -> Json {
    let requests = graph.pending().into_iter().map(|request| match request {
        Request::Resolve { ticket, importer, specifier, at } => {
            let mut out = fields([
                ("ticket", Json::uint(u64::from(ticket.get()))),
                ("kind", Json::str("resolve")),
                ("importer", importer.as_ref().map_or(Json::Null, |m| Json::str(m.as_str()))),
                ("specifier", Json::str(specifier)),
            ]);
            let source = importer.as_ref().and_then(|m| graph.source(m));
            if let (Some(span), Some(source)) = (at, source) {
                let start = source.position(span.start);
                out.push((
                    "at".to_owned(),
                    Json::object([
                        ("start", Json::uint(u64::from(span.start))),
                        ("end", Json::uint(u64::from(span.end))),
                        ("line", Json::uint(u64::from(start.line))),
                        ("col", Json::uint(u64::from(start.utf16_column))),
                    ]),
                ));
            }
            Json::Object(out)
        }
        Request::Load { ticket, module } => Json::object([
            ("ticket", Json::uint(u64::from(ticket.get()))),
            ("kind", Json::str("load")),
            ("module", Json::str(module.as_str())),
        ]),
    });
    Json::Array(requests.collect())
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
