//! The editor state of one LSP session: the open documents, their paths, the
//! document analysis starts from, the shared frontend session, its cache and
//! the navigation snapshot. It answers editor queries and returns the
//! diagnostics to publish; it knows nothing of the JSON-RPC transport.

use std::{collections::HashMap, path::PathBuf};

use bn_frontend::{editor_cache::EditorCache, frontend_session::FrontendSession};
use bn_source::SourceFile;
use lsp_types::{
    CompletionParams, CompletionResponse, Diagnostic as LspDiagnostic, DiagnosticSeverity,
    DidChangeTextDocumentParams, DocumentSymbolParams, FoldingRange, FoldingRangeParams,
    GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents, HoverParams, Location,
    MarkupContent, MarkupKind, ReferenceParams, Uri,
};

use crate::{
    MAX_DOCUMENT_BYTES, NavigationSnapshot, completion_items, compute_folding_ranges,
    diagnostics::{analyze_open_documents, lsp_range, uri_to_path},
    document_symbols,
};

/// The diagnostics to publish for one document.
pub(crate) type Publication = (Uri, Vec<LspDiagnostic>);

/// The documents an editor has open and what the frontend knows of them.
#[derive(Default)]
pub(crate) struct EditorSession {
    documents: HashMap<String, SourceFile>,
    paths: HashMap<String, PathBuf>,
    /// The document analysis starts from: the last one opened or edited that
    /// the current analysis does not already reach.
    active: Option<Uri>,
    frontend: FrontendSession,
    cache: EditorCache,
    navigation: NavigationSnapshot,
    workspace_root: Option<PathBuf>,
}

impl EditorSession {
    pub(crate) fn new(workspace_root: Option<PathBuf>) -> Self {
        Self {
            workspace_root,
            ..Self::default()
        }
    }

    /// `textDocument/didOpen`: stores the text and analyzes again.
    ///
    /// # Errors
    ///
    /// An open document URI that does not parse back as a URI.
    pub(crate) fn open(&mut self, uri: Uri, text: String) -> Result<Vec<Publication>, String> {
        self.store(&uri, text);
        self.analyze_from(uri)
    }

    /// `textDocument/didChange` (full sync), for a batch of changes queued
    /// together: each stores its last full text, in order; the batch is
    /// analyzed once, from the last document changed.
    ///
    /// # Errors
    ///
    /// An open document URI that does not parse back as a URI.
    pub(crate) fn change(
        &mut self,
        changes: Vec<DidChangeTextDocumentParams>,
    ) -> Result<Vec<Publication>, String> {
        let mut latest = None;
        for params in changes {
            if let Some(change) = params.content_changes.into_iter().last() {
                let uri = params.text_document.uri;
                self.store(&uri, change.text);
                latest = Some(uri);
            }
        }
        match latest {
            Some(uri) => self.analyze_from(uri),
            None => Ok(Vec::new()),
        }
    }

    /// `textDocument/didClose`: forgets the document, clears its diagnostics
    /// and analyzes again from the document that stays active; with none open
    /// the session starts afresh.
    ///
    /// # Errors
    ///
    /// An open document URI that does not parse back as a URI.
    pub(crate) fn close(&mut self, uri: &Uri) -> Result<Vec<Publication>, String> {
        let key = uri.to_string();
        self.documents.remove(&key);
        if let Some(path) = self.paths.remove(&key) {
            let source = SourceFile::new(path.display().to_string(), "").source_id;
            let _ = self.frontend.remove(source);
        }
        let mut published = vec![(uri.clone(), Vec::new())];
        if self
            .active
            .as_ref()
            .is_some_and(|open| open.as_str() == key)
        {
            self.active = self.paths.keys().min().and_then(|open| open.parse().ok());
        }
        if let Some(open) = self.active.clone() {
            published.extend(self.analyze(&open)?);
        } else {
            self.frontend = FrontendSession::default();
            self.cache = EditorCache::default();
            self.navigation = NavigationSnapshot::default();
        }
        Ok(published)
    }

    pub(crate) fn completion(&self, params: &CompletionParams) -> CompletionResponse {
        let position = &params.text_document_position;
        let items = self
            .documents
            .get(&position.text_document.uri.to_string())
            .map(|source| {
                completion_items(
                    source,
                    position.position,
                    &self.documents,
                    self.workspace_root.as_deref(),
                )
            })
            .unwrap_or_default();
        CompletionResponse::Array(items)
    }

    pub(crate) fn hover(&self, params: &HoverParams) -> Option<Hover> {
        let position = &params.text_document_position_params;
        self.navigation
            .hover(position.text_document.uri.as_str(), position.position)
            .map(|value| Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value,
                }),
                range: None,
            })
    }

    pub(crate) fn definition(&self, params: &GotoDefinitionParams) -> GotoDefinitionResponse {
        let position = &params.text_document_position_params;
        GotoDefinitionResponse::Array(
            self.navigation
                .definition(position.text_document.uri.as_str(), position.position),
        )
    }

    pub(crate) fn references(&self, params: &ReferenceParams) -> Vec<Location> {
        let position = &params.text_document_position;
        self.navigation.references(
            position.text_document.uri.as_str(),
            position.position,
            params.context.include_declaration,
        )
    }

    pub(crate) fn document_symbols(&self, params: &DocumentSymbolParams) -> Vec<serde_json::Value> {
        self.documents
            .get(&params.text_document.uri.to_string())
            .map_or_else(Vec::new, document_symbols)
    }

    pub(crate) fn folding_ranges(&self, params: &FoldingRangeParams) -> Vec<FoldingRange> {
        self.documents
            .get(&params.text_document.uri.to_string())
            .map_or_else(Vec::new, compute_folding_ranges)
    }

    /// Whether the frontend session holds a snapshot of `source`.
    #[cfg(test)]
    pub(crate) fn holds(&self, source: bn_source::SourceId) -> bool {
        self.frontend.snapshot(source).is_some()
    }

    #[cfg(test)]
    pub(crate) fn document(&self, uri: &str) -> Option<&SourceFile> {
        self.documents.get(uri)
    }

    #[cfg(test)]
    pub(crate) fn path(&self, uri: &str) -> Option<&PathBuf> {
        self.paths.get(uri)
    }

    /// Makes `uri` the active document unless the current analysis already
    /// reaches it, then analyzes from the active document.
    fn analyze_from(&mut self, uri: Uri) -> Result<Vec<Publication>, String> {
        if !self.navigation.contains_document(uri.as_str()) {
            self.active = Some(uri.clone());
        }
        let target = self.active.clone().unwrap_or(uri);
        self.analyze(&target)
    }

    fn store(&mut self, uri: &Uri, text: String) {
        let key = uri.to_string();
        if !self.paths.contains_key(&key)
            && let Some(path) = uri_to_path(uri)
        {
            self.paths
                .insert(key.clone(), path.canonicalize().unwrap_or(path));
        }
        self.documents
            .insert(key.clone(), SourceFile::new(key, text));
    }

    /// Analyzes the open documents from `uri`; the diagnostics of every
    /// document the analysis reached, in URI order so the client receives
    /// them in the same order on every run.
    fn analyze(&mut self, uri: &Uri) -> Result<Vec<Publication>, String> {
        if self
            .documents
            .get(uri.as_str())
            .is_some_and(|source| source.text.len() > MAX_DOCUMENT_BYTES)
        {
            self.navigation = NavigationSnapshot::default();
            return Ok(vec![(uri.clone(), vec![oversized_document()])]);
        }
        let Some(entry) = self.paths.get(uri.as_str()) else {
            return Ok(Vec::new());
        };
        let analyzed = analyze_open_documents(
            entry,
            &self.documents,
            &self.paths,
            &mut self.frontend,
            &mut self.cache,
        );
        self.navigation = analyzed.navigation;
        let mut published = analyzed.diagnostics.into_iter().collect::<Vec<_>>();
        published.sort_by(|left, right| left.0.cmp(&right.0));
        published
            .into_iter()
            .map(|(open_uri, diagnostics)| {
                open_uri
                    .parse::<Uri>()
                    .map(|open_uri| (open_uri, diagnostics))
                    .map_err(|error| {
                        bn_catalog::fill(
                            "protocol",
                            "language.invalid_document_uri",
                            &[("error", &error)],
                        )
                    })
            })
            .collect()
    }
}

fn oversized_document() -> LspDiagnostic {
    LspDiagnostic {
        range: lsp_range(1, 1, 1, 1),
        severity: Some(DiagnosticSeverity::ERROR),
        code: None,
        code_description: None,
        source: Some("bn".into()),
        message: bn_catalog::text("protocol", "language.document_too_large").to_owned(),
        related_information: None,
        tags: None,
        data: None,
    }
}
