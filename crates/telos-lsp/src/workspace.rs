//! Full-document synchronization. Each buffer is an independent entry script.

use std::collections::BTreeMap;

use lsp_server::Notification;
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    PublishDiagnosticsParams, Range, TextDocumentPositionParams, Uri,
};

use crate::analysis::{Analysis, Target, analyze};

#[derive(Default)]
pub(crate) struct Workspace {
    documents: BTreeMap<Uri, Document>,
}

struct Document {
    version: i32,
    text: String,
    analysis: Analysis,
}

impl Workspace {
    pub(crate) fn text(&self, uri: &Uri) -> Option<&str> {
        self.documents.get(uri).map(|d| d.text.as_str())
    }

    pub(crate) fn lookup(&self, query: &TextDocumentPositionParams) -> Option<(Range, &Target)> {
        self.documents.get(&query.text_document.uri)?.analysis.lookup(query.position)
    }

    pub(crate) fn update(&mut self, n: Notification) -> Option<Vec<PublishDiagnosticsParams>> {
        let mut out = Vec::new();
        let changed = match n.method.as_str() {
            "textDocument/didOpen" => {
                let p: DidOpenTextDocumentParams = serde_json::from_value(n.params).ok()?;
                let doc = p.text_document;
                self.documents.insert(
                    doc.uri.clone(),
                    Document {
                        version: doc.version,
                        text: doc.text,
                        analysis: Analysis::default(),
                    },
                );
                doc.uri
            }
            "textDocument/didChange" => {
                let p: DidChangeTextDocumentParams = serde_json::from_value(n.params).ok()?;
                let doc = p.text_document;
                let current = self.documents.get_mut(&doc.uri)?;
                if doc.version <= current.version
                    || p.content_changes.iter().any(|c| c.range.is_some())
                {
                    return None;
                }
                current.text = p.content_changes.into_iter().next_back()?.text;
                current.version = doc.version;
                doc.uri
            }
            "textDocument/didClose" => {
                let p: DidCloseTextDocumentParams = serde_json::from_value(n.params).ok()?;
                let uri = p.text_document.uri;
                self.documents.remove(&uri)?;
                out.push(PublishDiagnosticsParams::new(uri.clone(), Vec::new(), None));
                uri
            }
            _ => return None,
        };
        // A newly opened module can satisfy a previously unresolved import.
        let affected: Vec<_> = self
            .documents
            .iter()
            .filter(|(uri, doc)| **uri == changed || doc.analysis.dependencies.contains(&changed))
            .map(|(uri, _)| uri.clone())
            .collect();
        for uri in affected {
            let (analysis, diagnostics) = analyze(self, &uri);
            let doc = self.documents.get_mut(&uri)?;
            doc.analysis = analysis;
            out.push(PublishDiagnosticsParams::new(uri, diagnostics, Some(doc.version)));
        }
        Some(out)
    }
}
