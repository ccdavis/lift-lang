//! `lift-lsp`: the Lift language server. Speaks LSP over stdio, so any
//! LSP-capable editor (VS Code, Neovim, Helix, Zed, …) can drive it.
//!
//! Build/run: `cargo run --features lsp --bin lift-lsp`

use lift_lang::lsp::backend::Backend;
use tower_lsp::{LspService, Server};

#[tokio::main]
async fn main() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::new(Backend::new);
    Server::new(stdin, stdout, socket).serve(service).await;
}
