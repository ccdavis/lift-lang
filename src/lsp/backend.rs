//! The `tower-lsp` server. Holds the open-document store and translates LSP
//! notifications/requests into calls on the analysis + completion layers.

use dashmap::DashMap;
use ropey::Rope;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::lsp::{analysis, completion};

pub struct Backend {
    client: Client,
    /// Open documents, keyed by URI. A `Rope` gives cheap line/offset lookups
    /// for position conversion.
    documents: DashMap<Url, Rope>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: DashMap::new(),
        }
    }

    /// Re-analyze a document and push diagnostics to the client.
    async fn publish(&self, uri: Url) {
        let diagnostics = match self.documents.get(&uri) {
            Some(rope) => analysis::analyze(&rope),
            None => return,
        };
        self.client
            .publish_diagnostics(uri, diagnostics, None)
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
        let uri = params.text_document.uri;
        self.documents
            .insert(uri.clone(), Rope::from_str(&params.text_document.text));
        self.publish(uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        // With FULL sync there is exactly one change holding the whole text.
        if let Some(change) = params.content_changes.into_iter().next_back() {
            let uri = params.text_document.uri;
            self.documents
                .insert(uri.clone(), Rope::from_str(&change.text));
            self.publish(uri).await;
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
            Some(rope) => completion::completions(&rope, pos, params.context.as_ref()),
            None => return Ok(None),
        };
        Ok(Some(CompletionResponse::Array(items)))
    }
}
