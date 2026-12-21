//! Project Telos source spans and checked interfaces onto the open entry document.

use std::collections::{BTreeMap, BTreeSet};

use lsp_types::{Diagnostic, DiagnosticSeverity, Location, NumberOrString, Position, Range, Uri};
use telos_core::{Severity, Source, SourceMap, Span};
use telos_modules::{Limits, Loaded, ModuleHost, ModuleId, load_graph_with_references};
use telos_syntax::ast::Decl;

use crate::workspace::Workspace;

#[derive(Default)]
pub(crate) struct Analysis {
    pub(crate) dependencies: BTreeSet<Uri>,
    references: Vec<(Range, String)>,
    targets: BTreeMap<String, Target>,
}

pub(crate) struct Target {
    pub(crate) description: String,
    pub(crate) location: Option<Location>,
}

impl Analysis {
    pub(crate) fn lookup(&self, position: Position) -> Option<(Range, &Target)> {
        let (range, name) =
            self.references.iter().find(|(r, _)| r.start <= position && position < r.end)?;
        Some((*range, self.targets.get(name)?))
    }
}

fn range(source: &Source, span: Span) -> Range {
    let position = |p: telos_core::Position| Position::new(p.line - 1, p.utf16_column - 1);
    let (start, end) = source.span_positions(span);
    Range::new(position(start), position(end))
}

fn diagnostics(sources: &SourceMap, findings: Vec<telos_core::Diagnostic>) -> Vec<Diagnostic> {
    let Some((_, entry)) = sources.iter().next() else { return Vec::new() };
    // Other open documents publish their own diagnostics. Never place their
    // offsets in this buffer. A finding without a span belongs to the entry.
    findings
        .into_iter()
        .filter_map(|d| {
            let span = d.span.unwrap_or(Span::empty(0));
            if span.start > entry.len() {
                return None;
            }
            let severity = match d.severity {
                Severity::Error => DiagnosticSeverity::ERROR,
                Severity::Warning => DiagnosticSeverity::WARNING,
                Severity::Incomplete => DiagnosticSeverity::INFORMATION,
            };
            Some(Diagnostic {
                range: range(entry, span),
                severity: Some(severity),
                code: Some(NumberOrString::String(d.code.to_string())),
                source: Some("telos".into()),
                message: d.message,
                ..Diagnostic::default()
            })
        })
        .collect()
}

pub(crate) fn analyze(workspace: &Workspace, uri: &Uri) -> (Analysis, Vec<Diagnostic>) {
    let mut analysis = Analysis::default();
    let mut host = Buffers { workspace, entry: uri, dependencies: &mut analysis.dependencies };
    let mut uses = Vec::new();
    let len = workspace.text(uri).map_or(0, str::len);
    let graph = load_graph_with_references(
        &mut host,
        uri.as_str(),
        Limits::default(),
        &mut |span, name| {
            if (span.start as usize) < len {
                uses.push((span, name.to_owned()));
            }
        },
    );
    let mut linked = match graph {
        Ok(linked) => linked,
        Err(e) => return (analysis, diagnostics(&e.sources, e.diagnostics)),
    };
    let Some((_, entry)) = linked.sources.iter().next() else { return (analysis, Vec::new()) };
    // Lowering may append library declarations with synthetic source spans.
    let source_decls = linked.program.decls.len();
    telos_syntax::library::link(&mut linked.program);
    let mut report = telos_check::check(&linked.program);
    for d in &mut report.diagnostics {
        d.message = linked.source_names(&d.message, d.span.map(|s| s.start));
    }
    for decl in &linked.program.decls[..source_decls] {
        let ident = decl.name();
        let name = &ident.name;
        if matches!(decl, Decl::Type(_)) || name.starts_with('#') {
            continue;
        }
        let Some((source, span)) = linked.sources.local(ident.span) else { continue };
        let Some(written) = source.slice(span) else { continue };
        if name.split('@').next() != Some(written) {
            continue;
        }
        if source.name() == entry.name() {
            uses.push((span, name.clone()));
        }
        let location = source
            .name()
            .parse::<Uri>()
            .ok()
            .filter(|u| workspace.text(u).is_some())
            .map(|u| Location::new(u, range(source, span)));
        let description = if let Some(signature) = report.signatures.get(name) {
            let mut text = format!("{written}: {}", signature.ty);
            if !signature.requires.is_empty() {
                text.push_str(&format!(" requires {{ {} }}", signature.requires.join(", ")));
            }
            if !signature.callback_params.is_empty() {
                text.push_str("\nAlso requires the effects of callback arguments.");
            }
            linked.source_names(&text, None)
        } else if matches!(decl, Decl::Effect(_)) {
            format!("effect {written}")
        } else if matches!(decl, Decl::Error(_) | Decl::ErrorSet(_)) {
            format!("error {written}")
        } else {
            continue;
        };
        analysis.targets.insert(name.clone(), Target { description, location });
    }
    analysis.references = uses.into_iter().map(|(span, name)| (range(entry, span), name)).collect();
    (analysis, diagnostics(&linked.sources, report.diagnostics))
}

// As in the CLI, paths are relative to the entry's directory, even for
// transitive imports. The graph handles std/ before consulting this host.
struct Buffers<'a> {
    workspace: &'a Workspace,
    entry: &'a Uri,
    dependencies: &'a mut BTreeSet<Uri>,
}

impl Buffers<'_> {
    fn uri(&self, id: &str) -> Result<Uri, String> {
        if id == self.entry.as_str() {
            return Ok(self.entry.clone());
        }
        let (root, _) = self.entry.as_str().rsplit_once('/').ok_or("no entry directory")?;
        format!("{root}/{id}.telos").parse().map_err(|_| "invalid module URI".into())
    }
}

impl ModuleHost for Buffers<'_> {
    fn resolve(
        &mut self,
        importer: Option<&ModuleId>,
        specifier: &str,
    ) -> Result<ModuleId, String> {
        let uri = self.uri(specifier)?;
        if importer.is_some() {
            if uri == *self.entry {
                return Ok(ModuleId::new(self.entry.as_str()));
            }
            self.dependencies.insert(uri.clone());
            if self.workspace.text(&uri).is_none() {
                return Err(format!("open {} in this editor session", uri.as_str()));
            }
        }
        Ok(ModuleId::new(specifier))
    }

    fn load(&mut self, module: &ModuleId) -> Result<Loaded, String> {
        let uri = self.uri(module.as_str())?;
        let text = self.workspace.text(&uri).ok_or("document closed")?.to_owned();
        Ok(Loaded { origin: uri.as_str().to_owned(), text })
    }
}
