//! The runner as a module host (spec §11.5), for cases with `modules`.
//!
//! The case's source is the entry module `main`; its `modules` map logical paths to
//! files. Resolution is exact: an import names a module of the case or does not
//! resolve, and nothing is read from the file system or the network while linking.
//! The linked program has one span space, the entry first at base 0, so a span in
//! the entry is already in the case source's own space; a span in another module has
//! no location in the case.

use telos_core::{Diagnostic, Phase, Severity, Source, SourceMap, Span};
use telos_modules::{Linked, Loaded, ModuleHost, ModuleId, Rejected, load_graph};

use crate::adapter::Failed;
use crate::format::{ENTRY_MODULE, FailureKind};

struct CaseHost<'a> {
    entry: &'a Source,
    modules: &'a [(String, Source)],
}

impl CaseHost<'_> {
    fn source(&self, path: &str) -> Option<&Source> {
        if path == ENTRY_MODULE {
            return Some(self.entry);
        }
        self.modules.iter().find(|(p, _)| p == path).map(|(_, s)| s)
    }
}

impl ModuleHost for CaseHost<'_> {
    fn resolve(
        &mut self,
        importer: Option<&ModuleId>,
        specifier: &str,
    ) -> Result<ModuleId, String> {
        if importer.is_none() {
            return Ok(ModuleId::new(ENTRY_MODULE));
        }
        match self.source(specifier) {
            Some(_) => Ok(ModuleId::new(specifier)),
            None => Err(format!("the case has no module {specifier}")),
        }
    }

    fn load(&mut self, module: &ModuleId) -> Result<Loaded, String> {
        let source = self.source(module.as_str()).ok_or("not a module of the case")?;
        Ok(Loaded { origin: source.name().to_owned(), text: source.text().to_owned() })
    }
}

/// Load and link the graph of `entry` (the module `main`) and `modules`.
///
/// # Errors
///
/// The linker's rejection: syntax, resolution and name errors in any module.
pub fn link(entry: &Source, modules: &[(String, Source)]) -> Result<Linked, Rejected> {
    load_graph(&mut CaseHost { entry, modules }, ENTRY_MODULE)
}

/// `span` if it lies in the entry, the first source of `map`; `None` otherwise.
#[must_use]
pub fn entry_span(map: &SourceMap, span: Option<Span>) -> Option<Span> {
    let span = span?;
    let (base, entry) = map.iter().next()?;
    let (source, local) = map.local(span)?;
    (base == 0 && std::ptr::eq(source, entry)).then_some(local)
}

/// Whether `d` is a parse error. The linker reports graph errors (an unresolved
/// module, a cycle) in the syntax phase too; the case format counts them, like name
/// errors, as static rejections (`runtime`).
#[must_use]
pub fn is_parse_error(d: &Diagnostic) -> bool {
    d.phase == Phase::Syntax && d.code.as_str() == "syntax"
}

/// How a linking rejection fails the load: its first error, `syntax` for a parse
/// error and `runtime` otherwise, the span made entry-local.
#[must_use]
pub fn rejection(rejected: &Rejected) -> Failed {
    let Some(d) = rejected.diagnostics.iter().find(|d| d.severity == Severity::Error) else {
        return Failed { kind: FailureKind::Runtime, span: None, message: None };
    };
    Failed {
        kind: if is_parse_error(d) { FailureKind::Syntax } else { FailureKind::Runtime },
        span: entry_span(&rejected.sources, d.span),
        message: Some(d.message.clone()),
    }
}
