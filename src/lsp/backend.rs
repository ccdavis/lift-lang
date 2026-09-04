//! The `tower-lsp` server. Holds the open-document store and translates LSP
//! notifications/requests into calls on the analysis + completion layers.

use dashmap::DashMap;
use ropey::Rope;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::lsp::completion::CompletionSnapshot;
use crate::lsp::{analysis, completion};

/// An open document: its text plus the completion snapshot from the most recent
/// revision that parsed.
///
/// `completions` deliberately lags the text. Mid-edit buffers usually don't
/// parse — `foo.` while reaching for a method is the common case — and
/// re-deriving symbols from unparseable text would leave completion with
/// nothing but built-ins. Keeping the last good snapshot means completion still
/// knows about the user's own functions and methods while they type.
struct Document {
    rope: Rope,
    completions: CompletionSnapshot,
}

pub struct Backend {
    client: Client,
    /// Open documents, keyed by URI. A `Rope` gives cheap line/offset lookups
    /// for position conversion.
    documents: DashMap<Url, Document>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: DashMap::new(),
        }
    }

    /// Replace a document's text, re-analyze it, and push diagnostics.
    ///
    /// `version` is echoed back to the client so it can discard diagnostics that
    /// arrive out of order — with FULL sync each change spawns an independent
    /// task, and nothing otherwise orders their publishes.
    async fn update(&self, uri: Url, text: String, version: i32) {
        let rope = Rope::from_str(&text);
        let analysis = analysis::analyze(&rope);

        match self.documents.get_mut(&uri) {
            Some(mut doc) => {
                doc.rope = rope;
                // Only advance the snapshot when this revision parsed.
                if let Some(completions) = analysis.completions {
                    doc.completions = completions;
                }
            }
            None => {
                // A document that has never parsed still gets keywords and
                // built-in methods.
                let completions = analysis
                    .completions
                    .unwrap_or_else(|| completion::snapshot(&analysis::builtins_only()));
                self.documents
                    .insert(uri.clone(), Document { rope, completions });
            }
        }

        self.client
            .publish_diagnostics(uri, analysis.diagnostics, Some(version))
            .await;
    }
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
            // Reuses the snapshot from the last revision that parsed — no
            // re-parse on the completion path.
            Some(doc) => {
                completion::completions(&doc.rope, pos, params.context.as_ref(), &doc.completions)
            }
            None => return Ok(None),
        };
        Ok(Some(CompletionResponse::Array(items)))
    }
}
