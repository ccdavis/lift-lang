//! Language Server Protocol support for Lift (behind the `lsp` feature).
//!
//! The server reuses the library's parser (`crate::grammar`) and semantic
//! analyzer (`Expr::prepare`) directly, so diagnostics match the CLI exactly.
//! See `backend::Backend` for the `tower-lsp` entry point.
//!
//! Dependency note: `tower-lsp` (0.20) is no longer maintained upstream. It
//! works, and its surface here is small (`LanguageServer`, `LspService`,
//! `Server`, `Client`), so it stays for now. Candidates when it has to go:
//! `tower-lsp-server` (a maintained fork, near drop-in), `async-lsp`
//! (tower-based, actively developed) and `lsp-server` (rust-analyzer's
//! synchronous transport; would replace the async runtime as well).

pub mod analysis;
pub mod backend;
pub mod completion;
pub mod conversions;
pub mod index;
