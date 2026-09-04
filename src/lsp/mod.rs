//! Language Server Protocol support for Lift (behind the `lsp` feature).
//!
//! The server reuses the library's parser (`crate::grammar`) and semantic
//! analyzer (`Expr::prepare`) directly, so diagnostics match the CLI exactly.
//! See `backend::Backend` for the `tower-lsp` entry point.

pub mod analysis;
pub mod backend;
pub mod completion;
pub mod conversions;
