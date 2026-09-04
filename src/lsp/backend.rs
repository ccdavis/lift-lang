//! The `tower-lsp` server. Holds the open-document store and translates LSP
//! notifications/requests into calls on the analysis, completion and index
//! layers.

use std::sync::atomic::{AtomicU64, Ordering};

use dashmap::DashMap;
use ropey::Rope;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::lsp::analysis::{self, Analysis, Snapshot};
use crate::lsp::completion;
use crate::lsp::conversions::{position_to_byte, span_to_range};
use crate::lsp::index::{DefKind, Index, SymbolNode};

/// An open document: its current text, plus the snapshot (completion items
/// and definition index) from the most recent revision that parsed.
///
/// The snapshot deliberately lags the text. Mid-edit buffers usually don't
/// parse — `foo.` while reaching for a method is the common case — and
/// re-deriving symbols from unparseable text would leave completion with
/// nothing but built-ins. Keeping the last good snapshot means completion,
/// hover and go-to-definition still know about the user's own functions and
/// methods while they type. `snapshot_rope` is the text that snapshot's byte
/// spans refer to, so positions are converted against the right revision.
struct Document {
    rope: Rope,
    /// Version of `rope`, from the client. Analyses finishing for an older
    /// version are dropped: a newer one is queued or already published.
    version: i32,
    /// Distinguishes this open of the URI from an earlier one. Versions
    /// restart when a client closes and reopens a file, so a version match
    /// alone could let an analysis of the previous open's text through.
    generation: u64,
    snapshot: Snapshot,
    snapshot_rope: Rope,
    /// The latest revision waiting to be analyzed. Every update overwrites it,
    /// so a burst of edits is analyzed once, at its final state.
    pending: Option<(Rope, i32)>,
    /// Whether an analysis loop for this document is running. At most one runs
    /// per document, which is what keeps `publishDiagnostics` in version
    /// order without any lock held across an `.await`.
    analyzing: bool,
}

impl Document {
    fn new(rope: Rope, version: i32, generation: u64) -> Document {
        Document {
            snapshot_rope: rope.clone(),
            rope,
            version,
            generation,
            snapshot: Snapshot::builtins_only(),
            pending: None,
            analyzing: false,
        }
    }
}

pub struct Backend {
    client: Client,
    /// Open documents, keyed by URI. A `Rope` gives cheap line/offset lookups
    /// for position conversion.
    documents: DashMap<Url, Document>,
    /// Source of `Document::generation` values.
    next_generation: AtomicU64,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: DashMap::new(),
            next_generation: AtomicU64::new(0),
        }
    }

    fn new_document(&self, rope: Rope, version: i32) -> Document {
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        Document::new(rope, version, generation)
    }

    /// Replace a document's text and queue it for analysis.
    ///
    /// The text and version are stored immediately, so completion sees the
    /// latest buffer even while analysis runs. If no analysis loop is running
    /// for the document this call becomes it and returns once the queue is
    /// drained; otherwise the running loop picks the new revision up.
    async fn update(&self, uri: Url, text: String, version: i32) {
        let rope = Rope::from_str(&text);
        let run_loop = {
            let mut doc = self
                .documents
                .entry(uri.clone())
                .or_insert_with(|| self.new_document(rope.clone(), version));
            doc.rope = rope.clone();
            doc.version = version;
            doc.pending = Some((rope, version));
            !std::mem::replace(&mut doc.analyzing, true)
        };
        if run_loop {
            self.analyze_pending(uri).await;
        }
    }

    /// Analyze revisions of `uri` until none is pending, publishing
    /// diagnostics for each one that is still current when it finishes.
    async fn analyze_pending(&self, uri: Url) {
        loop {
            let (rope, version, generation) = {
                let Some(mut doc) = self.documents.get_mut(&uri) else {
                    return; // closed meanwhile
                };
                match doc.pending.take() {
                    Some((rope, version)) => (rope, version, doc.generation),
                    None => {
                        doc.analyzing = false;
                        return;
                    }
                }
            };
            let analysis = analyze_off_task(rope.clone()).await;
            if self.apply(&uri, generation, version, &rope, analysis.snapshot) {
                self.client
                    .publish_diagnostics(uri.clone(), analysis.diagnostics, Some(version))
                    .await;
            }
        }
    }

    /// Store the outcome of analyzing `version` of `uri` (as opened in
    /// `generation`). Returns `false`, touching nothing, when the document was
    /// closed or reopened since, or has moved on to a newer version — that
    /// version's own analysis supersedes this one.
    fn apply(
        &self,
        uri: &Url,
        generation: u64,
        version: i32,
        rope: &Rope,
        snapshot: Option<Snapshot>,
    ) -> bool {
        let Some(mut doc) = self.documents.get_mut(uri) else {
            return false;
        };
        if doc.generation != generation || doc.version != version {
            return false;
        }
        // Only advance the snapshot when this revision parsed.
        if let Some(snapshot) = snapshot {
            doc.snapshot = snapshot;
            doc.snapshot_rope = rope.clone();
        }
        true
    }
}

/// Run the analysis off the serve task, on its own large-stack thread, with
/// panics contained (see `analysis::analyze_isolated`).
async fn analyze_off_task(rope: Rope) -> Analysis {
    match tokio::task::spawn_blocking(move || analysis::analyze_isolated(&rope)).await {
        Ok(analysis) => analysis,
        Err(e) => Analysis::internal_error(format!("analysis task failed: {e}")),
    }
}

/// Build the `documentSymbol` tree for a snapshot.
fn document_symbols(index: &Index, rope: &Rope, nodes: &[SymbolNode]) -> Vec<DocumentSymbol> {
    nodes
        .iter()
        .filter_map(|node| {
            let def = index.definition(node.def);
            if def.span.is_none() || def.name_span.is_none() {
                return None;
            }
            let kind = match def.kind {
                DefKind::Variable | DefKind::Parameter => SymbolKind::VARIABLE,
                DefKind::Function => SymbolKind::FUNCTION,
                DefKind::Method => SymbolKind::METHOD,
                DefKind::Type if def.type_text.starts_with("struct(") => SymbolKind::STRUCT,
                DefKind::Type => SymbolKind::CLASS,
            };
            let children = document_symbols(index, rope, &node.children);
            #[allow(deprecated)] // `deprecated` is a required field of the struct
            Some(DocumentSymbol {
                name: def.name.clone(),
                detail: Some(def.type_text.clone()),
                kind,
                tags: None,
                deprecated: None,
                range: span_to_range(rope, def.span),
                selection_range: span_to_range(rope, def.name_span),
                children: (!children.is_empty()).then_some(children),
            })
        })
        .collect()
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            server_info: Some(ServerInfo {
                name: "lift-lsp".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
            capabilities: ServerCapabilities {
                // FULL sync keeps v1 simple: each change carries the whole
                // document, which we drop straight into a fresh Rope.
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![".".to_string()]),
                    ..Default::default()
                }),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                ..Default::default()
            },
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "lift-lsp initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        self.update(doc.uri, doc.text, doc.version).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        // With FULL sync there is exactly one change holding the whole text.
        if let Some(change) = params.content_changes.into_iter().next_back() {
            self.update(
                params.text_document.uri,
                change.text,
                params.text_document.version,
            )
            .await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.documents.remove(&uri);
        // Clear stale diagnostics for the closed file.
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;
        let items = match self.documents.get(&uri) {
            // Reads the current text but the snapshot from the last revision
            // that parsed — no re-parse on the completion path.
            Some(doc) => completion::completions(
                &doc.rope,
                pos,
                params.context.as_ref(),
                &doc.snapshot.completions,
            ),
            None => return Ok(None),
        };
        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let at = params.text_document_position_params;
        let Some(doc) = self.documents.get(&at.text_document.uri) else {
            return Ok(None);
        };
        let byte = position_to_byte(&doc.snapshot_rope, at.position);
        let Some((span, def)) = doc.snapshot.index.definition_at(byte) else {
            return Ok(None);
        };
        Ok(Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: format!("```lift\n{}\n```", def.hover_text()),
            }),
            range: Some(span_to_range(&doc.snapshot_rope, span)),
        }))
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let at = params.text_document_position_params;
        let uri = at.text_document.uri;
        let Some(doc) = self.documents.get(&uri) else {
            return Ok(None);
        };
        let byte = position_to_byte(&doc.snapshot_rope, at.position);
        let Some((_, def)) = doc.snapshot.index.definition_at(byte) else {
            return Ok(None);
        };
        if def.name_span.is_none() {
            // A synthesized name (a method's `self`) has nowhere to jump to.
            return Ok(None);
        }
        let range = span_to_range(&doc.snapshot_rope, def.name_span);
        Ok(Some(GotoDefinitionResponse::Scalar(Location::new(
            uri, range,
        ))))
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let Some(doc) = self.documents.get(&params.text_document.uri) else {
            return Ok(None);
        };
        let symbols = document_symbols(
            &doc.snapshot.index,
            &doc.snapshot_rope,
            doc.snapshot.index.symbols(),
        );
        Ok(Some(DocumentSymbolResponse::Nested(symbols)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower_lsp::LspService;

    fn uri() -> Url {
        Url::parse("file:///stale.lt").unwrap()
    }

    #[test]
    fn a_result_for_an_older_version_is_dropped() {
        let (service, _socket) = LspService::new(Backend::new);
        let backend = service.inner();
        let v1 = Rope::from_str("let a = 1;\noutput(a)");
        let v2 = Rope::from_str("let b = 2;\noutput(b)");
        backend
            .documents
            .insert(uri(), backend.new_document(v2.clone(), 2));

        // Version 1 finishes after version 2 was stored: dropped untouched.
        let a1 = analysis::analyze(&v1);
        assert!(!backend.apply(&uri(), 0, 1, &v1, a1.snapshot));
        let doc = backend.documents.get(&uri()).unwrap();
        assert!(doc.snapshot.index.definitions().is_empty());
        drop(doc);

        // The current version is applied.
        let a2 = analysis::analyze(&v2);
        assert!(backend.apply(&uri(), 0, 2, &v2, a2.snapshot));
        let doc = backend.documents.get(&uri()).unwrap();
        assert!(doc
            .snapshot
            .index
            .definitions()
            .iter()
            .any(|d| d.name == "b"));
        assert_eq!(doc.snapshot_rope.to_string(), v2.to_string());
    }

    #[test]
    fn a_result_for_a_closed_document_is_dropped() {
        let (service, _socket) = LspService::new(Backend::new);
        let backend = service.inner();
        let rope = Rope::from_str("let a = 1;\noutput(a)");
        let a = analysis::analyze(&rope);
        assert!(!backend.apply(&uri(), 0, 1, &rope, a.snapshot));
    }

    /// Clients restart at version 1 when they reopen a file, so a result from
    /// the previous open must not slip through on a version match alone.
    #[test]
    fn a_result_for_a_previous_open_of_the_file_is_dropped() {
        let (service, _socket) = LspService::new(Backend::new);
        let backend = service.inner();
        let old = Rope::from_str("let a = 1;\noutput(a)");
        let reopened = Rope::from_str("let b = 2;\noutput(b)");
        let first = backend.new_document(old.clone(), 1);
        let first_generation = first.generation;
        backend.documents.insert(uri(), first);
        // Close and reopen at version 1 with different text.
        backend.documents.remove(&uri());
        backend
            .documents
            .insert(uri(), backend.new_document(reopened.clone(), 1));

        let stale = analysis::analyze(&old);
        assert!(!backend.apply(&uri(), first_generation, 1, &old, stale.snapshot));
        let doc = backend.documents.get(&uri()).unwrap();
        assert!(doc.snapshot.index.definitions().is_empty());
        let current_generation = doc.generation;
        drop(doc);

        let fresh = analysis::analyze(&reopened);
        assert!(backend.apply(&uri(), current_generation, 1, &reopened, fresh.snapshot));
        let doc = backend.documents.get(&uri()).unwrap();
        assert!(doc
            .snapshot
            .index
            .definitions()
            .iter()
            .any(|d| d.name == "b"));
    }

    #[test]
    fn a_revision_that_does_not_parse_keeps_the_last_snapshot() {
        let (service, _socket) = LspService::new(Backend::new);
        let backend = service.inner();
        let good = Rope::from_str("let a = 1;\noutput(a)");
        backend
            .documents
            .insert(uri(), backend.new_document(good.clone(), 1));
        assert!(backend.apply(&uri(), 0, 1, &good, analysis::analyze(&good).snapshot));

        let broken = Rope::from_str("let a = 1;\noutput(a.)");
        {
            let mut doc = backend.documents.get_mut(&uri()).unwrap();
            doc.rope = broken.clone();
            doc.version = 2;
        }
        assert!(backend.apply(&uri(), 0, 2, &broken, analysis::analyze(&broken).snapshot));
        let doc = backend.documents.get(&uri()).unwrap();
        assert!(doc
            .snapshot
            .index
            .definitions()
            .iter()
            .any(|d| d.name == "a"));
        assert_eq!(doc.snapshot_rope.to_string(), good.to_string());
        assert_eq!(doc.rope.to_string(), broken.to_string());
    }

    #[test]
    fn document_symbols_are_nested_with_ranges_inside_their_parent() {
        let src = "let s = 'hi';\nfunction f(): Int {\n    let t = 1;\n    t\n};\noutput(f())";
        let rope = Rope::from_str(src);
        let snapshot = analysis::analyze(&rope).snapshot.unwrap();
        let symbols = document_symbols(&snapshot.index, &rope, snapshot.index.symbols());
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["s", "f"]);
        let f = &symbols[1];
        assert_eq!(f.kind, SymbolKind::FUNCTION);
        assert_eq!(f.detail.as_deref(), Some("(): Int"));
        assert_eq!(f.range.start, Position::new(1, 0));
        assert_eq!(f.range.end, Position::new(4, 1));
        assert_eq!(f.selection_range.start, Position::new(1, 9));
        assert_eq!(f.selection_range.end, Position::new(1, 10));
        let children = f.children.as_ref().expect("nested let");
        assert_eq!(children[0].name, "t");
        assert_eq!(children[0].kind, SymbolKind::VARIABLE);
        assert_eq!(children[0].range.start, Position::new(2, 4));
    }
}
