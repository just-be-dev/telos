//! The module graph as a resumable request/response state machine.
//!
//! [`ModuleGraph`] never reads a file: it asks its host to [`Resolve`](Request::Resolve)
//! specifiers to canonical [`ModuleId`]s and to [`Load`](Request::Load) the source of
//! each id, and accepts the answers in any order. A synchronous host answers in a loop
//! ([`load_graph`] with a [`ModuleHost`]); an asynchronous one keeps the graph across
//! awaits and answers when its promises settle.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use telos_core::{Diagnostic, Phase, Source, SourceMap, Span};

use crate::link::{self, Linked, Rejected};
use crate::{
    IMPORT_CYCLE, MODULE_DENIED, MODULE_LOAD_FAILED, TOO_MANY_MODULES, UNRESOLVED_MODULE, std_lib,
};

/// A host's canonical identity for a module, such as a root-relative logical path
/// (`counters/local`). Two specifiers the host resolves to one id are one module.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleId(String);

impl ModuleId {
    /// The id `id`.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Names one outstanding [`Request`]; each is answered once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket(u32);

impl Ticket {
    /// The ticket's number, for hosts that pass it through a foreign boundary.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// The ticket numbered `n`.
    #[must_use]
    pub const fn from_u32(n: u32) -> Self {
        Self(n)
    }
}

/// What the graph needs from its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Map `specifier`, written in `importer` (`None` for the entry), to a canonical
    /// id. Answer with [`ModuleGraph::resolved`] or [`ModuleGraph::failed`].
    Resolve {
        /// The ticket to answer.
        ticket: Ticket,
        /// The importing module; `None` for the entry.
        importer: Option<ModuleId>,
        /// The path as written, segments joined by `/`.
        specifier: String,
        /// The import within the importer's own text (a span of its source alone).
        at: Option<Span>,
    },
    /// Read the source of `module`. Answer with [`ModuleGraph::loaded`] or
    /// [`ModuleGraph::failed`].
    Load {
        /// The ticket to answer.
        ticket: Ticket,
        /// The module.
        module: ModuleId,
    },
}

impl Request {
    /// The ticket that answers it.
    #[must_use]
    pub const fn ticket(&self) -> Ticket {
        match self {
            Self::Resolve { ticket, .. } | Self::Load { ticket, .. } => *ticket,
        }
    }
}

/// An answer the graph refused; the graph is unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerError {
    /// No request with this ticket is outstanding (never issued, or answered already).
    UnknownTicket(Ticket),
    /// [`ModuleGraph::resolved`] for a load, or [`ModuleGraph::loaded`] for a resolve.
    WrongKind(Ticket),
}

impl fmt::Display for AnswerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTicket(t) => write!(f, "no request {} is outstanding", t.0),
            Self::WrongKind(t) => write!(f, "request {} asks for another kind of answer", t.0),
        }
    }
}

impl std::error::Error for AnswerError {}

/// Limits on what a host can make the graph hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most distinct modules, the entry and `std/` modules included.
    pub max_modules: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_modules: 4096 }
    }
}

/// How one `(importer, specifier)` came out.
#[derive(Clone, Debug)]
enum Resolution {
    Pending,
    Module(usize),
    Failed { code: telos_core::Code, reason: String },
}

#[derive(Clone, Debug)]
enum NodeState {
    Loading,
    Loaded {
        source: Source,
        /// The specifier of each import, in source order (empty after a syntax error).
        imports: Vec<(String, Span)>,
    },
    Failed {
        code: telos_core::Code,
        reason: String,
    },
}

#[derive(Clone, Debug)]
struct Node {
    id: ModuleId,
    state: NodeState,
}

#[derive(Clone, Debug)]
enum Pending {
    Resolve { importer: Option<usize>, specifier: String, at: Option<Span> },
    Load { node: usize },
}

/// A static module graph under construction: the entry and its transitive imports.
#[derive(Clone, Debug)]
pub struct ModuleGraph {
    limits: Limits,
    entry: String,
    nodes: Vec<Node>,
    by_id: HashMap<ModuleId, usize>,
    resolutions: HashMap<(Option<usize>, String), Resolution>,
    pending: BTreeMap<Ticket, Pending>,
    next_ticket: u32,
}

impl ModuleGraph {
    /// A graph for the entry `specifier`; its first request resolves it.
    #[must_use]
    pub fn new(entry: impl Into<String>) -> Self {
        Self::with_limits(entry, Limits::default())
    }

    /// [`new`](Self::new) with explicit limits.
    #[must_use]
    pub fn with_limits(entry: impl Into<String>, limits: Limits) -> Self {
        let mut graph = Self {
            limits,
            entry: entry.into(),
            nodes: Vec::new(),
            by_id: HashMap::new(),
            resolutions: HashMap::new(),
            pending: BTreeMap::new(),
            next_ticket: 0,
        };
        let entry = graph.entry.clone();
        graph.request_resolve(None, entry, None);
        graph
    }

    /// The outstanding requests, oldest first. Answering one may add more.
    #[must_use]
    pub fn pending(&self) -> Vec<Request> {
        self.pending.iter().map(|(t, p)| self.request(*t, p)).collect()
    }

    /// Whether every request has been answered: the graph is ready to [`link`](Self::link).
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.pending.is_empty()
    }

    /// Answer a [`Request::Resolve`] with the module's canonical id.
    ///
    /// # Errors
    ///
    /// An [`AnswerError`] if `ticket` is not an outstanding resolve.
    pub fn resolved(&mut self, ticket: Ticket, id: ModuleId) -> Result<(), AnswerError> {
        let Some(Pending::Resolve { .. }) = self.pending.get(&ticket) else {
            return Err(self.refusal(ticket));
        };
        let Some(Pending::Resolve { importer, specifier, .. }) = self.pending.remove(&ticket)
        else {
            unreachable!("checked above")
        };
        let resolution = match self.node_for(&id) {
            Ok(node) => Resolution::Module(node),
            Err((code, reason)) => Resolution::Failed { code, reason },
        };
        self.resolutions.insert((importer, specifier), resolution);
        Ok(())
    }

    /// Answer a [`Request::Load`] with the module's text; `origin` (a file path or URL)
    /// names it in diagnostics.
    ///
    /// # Errors
    ///
    /// An [`AnswerError`] if `ticket` is not an outstanding load.
    pub fn loaded(
        &mut self,
        ticket: Ticket,
        origin: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<(), AnswerError> {
        let Some(&Pending::Load { node }) = self.pending.get(&ticket) else {
            return Err(self.refusal(ticket));
        };
        self.pending.remove(&ticket);
        match Source::new(origin, text) {
            Ok(source) => self.accept(node, source),
            Err(e) => {
                let reason = e.to_string();
                self.nodes[node].state = NodeState::Failed { code: MODULE_LOAD_FAILED, reason };
            }
        }
        Ok(())
    }

    /// Answer any request with a failure; `reason` is the host's (`not found`,
    /// `access denied`) and appears in the diagnostic.
    ///
    /// # Errors
    ///
    /// [`AnswerError::UnknownTicket`] if `ticket` is not outstanding.
    pub fn failed(&mut self, ticket: Ticket, reason: impl Into<String>) -> Result<(), AnswerError> {
        self.refuse(ticket, None, reason.into())
    }

    /// Answer any request with a denial: the host will not let this program import
    /// the module (a policy, not a missing file). Reported as `module-denied` at the
    /// import, with `reason`.
    ///
    /// # Errors
    ///
    /// [`AnswerError::UnknownTicket`] if `ticket` is not outstanding.
    pub fn denied(&mut self, ticket: Ticket, reason: impl Into<String>) -> Result<(), AnswerError> {
        self.refuse(ticket, Some(MODULE_DENIED), reason.into())
    }

    /// The source of a loaded module, for hosts that locate a request's `at` span.
    #[must_use]
    pub fn source(&self, module: &ModuleId) -> Option<&Source> {
        match &self.nodes[*self.by_id.get(module)?].state {
            NodeState::Loaded { source, .. } => Some(source),
            _ => None,
        }
    }

    /// Link the complete graph into one program (see the crate documentation).
    ///
    /// # Errors
    ///
    /// [`Rejected`] with every graph and link diagnostic: unanswered requests,
    /// unresolved or unloadable modules, syntax errors, cycles, and name errors.
    pub fn link(self) -> Result<Linked, Rejected> {
        self.link_recording(&mut |_, _| {})
    }

    fn link_recording(self, reference: &mut dyn FnMut(Span, &str)) -> Result<Linked, Rejected> {
        let mut rejected = Rejected { diagnostics: Vec::new(), sources: SourceMap::new() };
        if !self.is_complete() {
            rejected.diagnostics.push(Diagnostic::error(
                Phase::Syntax,
                MODULE_LOAD_FAILED,
                format!(
                    "the module graph is incomplete: {} requests unanswered",
                    self.pending.len()
                ),
            ));
            return Err(rejected);
        }
        let entry = match self.resolutions.get(&(None, self.entry.clone())) {
            Some(Resolution::Module(node)) => *node,
            Some(Resolution::Failed { code, reason }) => {
                let message = format!("cannot resolve the entry module {}: {reason}", self.entry);
                rejected.diagnostics.push(Diagnostic::error(Phase::Syntax, *code, message));
                return Err(rejected);
            }
            Some(Resolution::Pending) | None => unreachable!("the graph is complete"),
        };
        if let NodeState::Failed { code, reason } = &self.nodes[entry].state {
            let message =
                format!("cannot load the entry module {}: {reason}", self.nodes[entry].id);
            rejected.diagnostics.push(Diagnostic::error(Phase::Syntax, *code, message));
            return Err(rejected);
        }
        let order = self.order(entry);
        // Lay the sources out in that order, the entry at base 0, and parse each where
        // it lies.
        let mut parsed: Vec<Option<link::Parsed>> = vec![None; self.nodes.len()];
        let mut bases = vec![0; self.nodes.len()];
        for &node in &order {
            let NodeState::Loaded { source, .. } = &self.nodes[node].state else { continue };
            match rejected.sources.add(source.clone()) {
                Ok(base) => bases[node] = base,
                Err(e) => {
                    let message = format!("the module graph is too large: {e}");
                    rejected.diagnostics.push(Diagnostic::error(
                        Phase::Syntax,
                        TOO_MANY_MODULES,
                        message,
                    ));
                    return Err(rejected);
                }
            }
            let options = telos_syntax::ParseOptions::default().at_base(bases[node]);
            match telos_syntax::parse_module_with(source, options) {
                Ok(module) => {
                    parsed[node] = Some(link::Parsed {
                        id: self.nodes[node].id.clone(),
                        module,
                        imports: Vec::new(),
                        entry: node == entry,
                        builtin: std_lib::module(self.nodes[node].id.as_str())
                            .is_some_and(|m| m.language),
                    });
                }
                Err(d) => rejected.diagnostics.push(d),
            }
        }
        // Each import's target, or why it has none.
        for &node in &order {
            let Some(p) = &mut parsed[node] else { continue };
            for import in &p.module.imports {
                let key = (Some(node), import.specifier());
                let at = import.path_span();
                let target = match self.resolutions.get(&key) {
                    Some(Resolution::Module(m)) => match &self.nodes[*m].state {
                        NodeState::Failed { code, reason } => {
                            let message =
                                format!("cannot load module {}: {reason}", self.nodes[*m].id);
                            let d = Diagnostic::error(Phase::Syntax, *code, message);
                            rejected.diagnostics.push(d.with_span(at));
                            None
                        }
                        _ => Some(*m),
                    },
                    Some(Resolution::Failed { code, reason }) => {
                        let message = format!("cannot resolve module {}: {reason}", key.1);
                        rejected
                            .diagnostics
                            .push(Diagnostic::error(Phase::Syntax, *code, message).with_span(at));
                        None
                    }
                    Some(Resolution::Pending) | None => None,
                };
                p.imports.push(target);
            }
        }
        self.reject_cycles(entry, &parsed, &mut rejected.diagnostics);
        if !rejected.diagnostics.is_empty() {
            return Err(rejected);
        }
        let modules: Vec<link::Parsed> = order.iter().filter_map(|n| parsed[*n].take()).collect();
        // Imports refer to graph nodes; renumber them to positions in `modules`.
        let position: HashMap<usize, usize> =
            order.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let modules = modules
            .into_iter()
            .map(|mut p| {
                for target in &mut p.imports {
                    *target = target.map(|n| position[&n]);
                }
                p
            })
            .collect();
        link::link(modules, rejected.sources, reference)
    }

    // --- internals --------------------------------------------------------------

    fn refuse(
        &mut self,
        ticket: Ticket,
        code: Option<telos_core::Code>,
        reason: String,
    ) -> Result<(), AnswerError> {
        match self.pending.remove(&ticket) {
            None => return Err(AnswerError::UnknownTicket(ticket)),
            Some(Pending::Resolve { importer, specifier, .. }) => {
                let code = code.unwrap_or(UNRESOLVED_MODULE);
                self.resolutions.insert((importer, specifier), Resolution::Failed { code, reason });
            }
            Some(Pending::Load { node }) => {
                let code = code.unwrap_or(MODULE_LOAD_FAILED);
                self.nodes[node].state = NodeState::Failed { code, reason };
            }
        }
        Ok(())
    }

    fn request(&self, ticket: Ticket, pending: &Pending) -> Request {
        match pending {
            Pending::Resolve { importer, specifier, at } => Request::Resolve {
                ticket,
                importer: importer.map(|n| self.nodes[n].id.clone()),
                specifier: specifier.clone(),
                at: *at,
            },
            Pending::Load { node } => {
                Request::Load { ticket, module: self.nodes[*node].id.clone() }
            }
        }
    }

    fn refusal(&self, ticket: Ticket) -> AnswerError {
        if self.pending.contains_key(&ticket) {
            AnswerError::WrongKind(ticket)
        } else {
            AnswerError::UnknownTicket(ticket)
        }
    }

    fn ticket(&mut self, pending: Pending) -> Ticket {
        let ticket = Ticket(self.next_ticket);
        self.next_ticket += 1;
        self.pending.insert(ticket, pending);
        ticket
    }

    /// Ask to resolve `specifier` from `importer`, unless that was asked already. A
    /// `std/` path is the language's and is answered here, from the bundled standard
    /// library; the host is asked only for other paths.
    fn request_resolve(&mut self, importer: Option<usize>, specifier: String, at: Option<Span>) {
        let key = (importer, specifier);
        if self.resolutions.contains_key(&key) {
            return;
        }
        if importer.is_some() && std_lib::reserved(&key.1) {
            let resolution = match self.node_for(&ModuleId::new(key.1.clone())) {
                Err((code, reason)) => Resolution::Failed { code, reason },
                Ok(node) => Resolution::Module(node),
            };
            self.resolutions.insert(key, resolution);
            return;
        }
        self.ticket(Pending::Resolve { importer: key.0, specifier: key.1.clone(), at });
        self.resolutions.insert(key, Resolution::Pending);
    }

    /// The node of `id`, created (with a load request) on first sight.
    fn node_for(&mut self, id: &ModuleId) -> Result<usize, (telos_core::Code, String)> {
        if let Some(&node) = self.by_id.get(id) {
            return Ok(node);
        }
        // `std/` ids are reserved: a standard module's source is the language's,
        // whoever resolved to it, and no host supplies another.
        let standard = std_lib::module(id.as_str());
        if standard.is_none() && std_lib::reserved(id.as_str()) {
            return Err((UNRESOLVED_MODULE, std_lib::missing(id.as_str())));
        }
        if self.nodes.len() >= self.limits.max_modules {
            let reason = format!("the graph has more than {} modules", self.limits.max_modules);
            return Err((TOO_MANY_MODULES, reason));
        }
        let node = self.nodes.len();
        self.nodes.push(Node { id: id.clone(), state: NodeState::Loading });
        self.by_id.insert(id.clone(), node);
        if let Some(standard) = standard {
            let source =
                Source::new(standard.origin(), standard.source).expect("std modules are small");
            self.accept(node, source);
        } else {
            self.ticket(Pending::Load { node });
        }
        Ok(node)
    }

    /// Record `node`'s source and ask for its imports. A syntax error is reported at
    /// link time, where the source has its final place.
    fn accept(&mut self, node: usize, source: Source) {
        let imports: Vec<(String, Span)> =
            telos_syntax::parse_module_with(&source, telos_syntax::ParseOptions::default())
                .map(|m| m.imports.iter().map(|i| (i.specifier(), i.path_span())).collect())
                .unwrap_or_default();
        for (specifier, at) in &imports {
            self.request_resolve(Some(node), specifier.clone(), Some(*at));
        }
        self.nodes[node].state = NodeState::Loaded { source, imports };
    }

    /// The loaded modules reachable from `entry`, depth first in import order, `entry`
    /// first: the order of the linked program's sources.
    fn order(&self, entry: usize) -> Vec<usize> {
        let mut seen = vec![false; self.nodes.len()];
        let mut order = Vec::new();
        let mut stack = vec![entry];
        while let Some(node) = stack.pop() {
            if std::mem::replace(&mut seen[node], true) {
                continue;
            }
            order.push(node);
            if let NodeState::Loaded { imports, .. } = &self.nodes[node].state {
                for (specifier, _) in imports.iter().rev() {
                    if let Some(Resolution::Module(m)) =
                        self.resolutions.get(&(Some(node), specifier.clone()))
                        && !seen[*m]
                    {
                        stack.push(*m);
                    }
                }
            }
        }
        order
    }

    /// Report each import that closes a cycle (spec §11.5: rejected in this revision).
    fn reject_cycles(
        &self,
        entry: usize,
        parsed: &[Option<link::Parsed>],
        out: &mut Vec<Diagnostic>,
    ) {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            New,
            Open,
            Done,
        }
        let mut marks = vec![Mark::New; self.nodes.len()];
        // An explicit stack of (node, next import index) for deep graphs.
        let mut path: Vec<(usize, usize)> = vec![(entry, 0)];
        marks[entry] = Mark::Open;
        while let Some(&mut (node, ref mut next)) = path.last_mut() {
            let imports = parsed[node].as_ref().map_or(&[][..], |p| &p.imports[..]);
            let Some(&target) = imports.get(*next) else {
                marks[node] = Mark::Done;
                path.pop();
                continue;
            };
            let index = *next;
            *next += 1;
            let Some(target) = target else { continue };
            match marks[target] {
                Mark::Done => {}
                Mark::New => {
                    marks[target] = Mark::Open;
                    path.push((target, 0));
                }
                Mark::Open => {
                    let start = path.iter().position(|(n, _)| *n == target).unwrap_or(0);
                    let mut names: Vec<&str> =
                        path[start..].iter().map(|(n, _)| self.nodes[*n].id.as_str()).collect();
                    names.push(self.nodes[target].id.as_str());
                    let at = parsed[node].as_ref().map(|p| p.module.imports[index].path_span());
                    let message = format!("import cycle: {}", names.join(" -> "));
                    let mut d = Diagnostic::error(Phase::Syntax, IMPORT_CYCLE, message);
                    if let Some(at) = at {
                        d = d.with_span(at);
                    }
                    out.push(d);
                }
            }
        }
    }
}

/// A loaded module's text and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    /// The name diagnostics use for it: a file path or URL.
    pub origin: String,
    /// The source text.
    pub text: String,
}

/// A host that answers synchronously.
pub trait ModuleHost {
    /// The canonical id of `specifier` written in `importer` (`None` for the entry).
    ///
    /// # Errors
    ///
    /// Why it does not resolve; the diagnostic quotes it.
    fn resolve(&mut self, importer: Option<&ModuleId>, specifier: &str)
    -> Result<ModuleId, String>;

    /// The source of `module`.
    ///
    /// # Errors
    ///
    /// Why it cannot be read; the diagnostic quotes it.
    fn load(&mut self, module: &ModuleId) -> Result<Loaded, String>;
}

/// Build the graph of `entry` by asking `host`, then link it.
///
/// # Errors
///
/// As [`ModuleGraph::link`].
pub fn load_graph(host: &mut dyn ModuleHost, entry: &str) -> Result<Linked, Rejected> {
    load_graph_with(host, entry, Limits::default())
}

/// [`load_graph`] with explicit limits.
///
/// # Errors
///
/// As [`ModuleGraph::link`].
pub fn load_graph_with(
    host: &mut dyn ModuleHost,
    entry: &str,
    limits: Limits,
) -> Result<Linked, Rejected> {
    load_graph_with_references(host, entry, limits, &mut |_, _| {})
}

/// Like [`load_graph_with`], reporting references to top-level values as the
/// linker resolves them. Each callback gets a span in the graph's source map
/// and the linked name. Local bindings, types and constructors are excluded.
/// Discard any partial results if linking fails.
///
/// # Errors
///
/// As [`ModuleGraph::link`].
pub fn load_graph_with_references(
    host: &mut dyn ModuleHost,
    entry: &str,
    limits: Limits,
    reference: &mut dyn FnMut(Span, &str),
) -> Result<Linked, Rejected> {
    let mut graph = ModuleGraph::with_limits(entry, limits);
    loop {
        let requests = graph.pending();
        if requests.is_empty() {
            break;
        }
        for request in requests {
            let answered = match request {
                Request::Resolve { ticket, importer, specifier, .. } => {
                    match host.resolve(importer.as_ref(), &specifier) {
                        Ok(id) => graph.resolved(ticket, id),
                        Err(reason) => graph.failed(ticket, reason),
                    }
                }
                Request::Load { ticket, module } => match host.load(&module) {
                    Ok(Loaded { origin, text }) => graph.loaded(ticket, origin, text),
                    Err(reason) => graph.failed(ticket, reason),
                },
            };
            answered.expect("each pending request is answered once");
        }
    }
    graph.link_recording(reference)
}

/// A host with every module in memory, keyed by logical path (`counters/local`).
/// Specifiers are absolute: a specifier is its own id.
#[derive(Clone, Debug, Default)]
pub struct MemoryHost {
    modules: BTreeMap<String, String>,
}

impl MemoryHost {
    /// An empty host.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add (or replace) the module at `path`.
    #[must_use]
    pub fn with(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.insert(path, text);
        self
    }

    /// Add (or replace) the module at `path`.
    pub fn insert(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.modules.insert(path.into(), text.into());
    }
}

impl ModuleHost for MemoryHost {
    fn resolve(
        &mut self,
        _importer: Option<&ModuleId>,
        specifier: &str,
    ) -> Result<ModuleId, String> {
        if self.modules.contains_key(specifier) {
            Ok(ModuleId::new(specifier))
        } else {
            Err("not found".to_owned())
        }
    }

    fn load(&mut self, module: &ModuleId) -> Result<Loaded, String> {
        let text = self.modules.get(module.as_str()).ok_or("not found")?;
        Ok(Loaded { origin: format!("{module}.telos"), text: text.clone() })
    }
}
