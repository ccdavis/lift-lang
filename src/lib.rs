// Lift language library
// This file exposes modules for integration tests

pub mod interpreter;
// pub mod semantic_analysis; // OLD - migrated to semantic/
pub mod compile_types;
pub mod compiler;
pub mod cranelift;
pub mod runtime;
pub mod semantic; // New modular semantic analysis
pub mod sets;
pub mod symboltable;
pub mod syntax;
pub mod value;

// Language Server Protocol implementation (optional). Reuses the parser and
// semantic analyzer above to provide diagnostics and completion to editors.
#[cfg(feature = "lsp")]
pub mod lsp;

// Re-export the grammar module
use lalrpop_util::lalrpop_mod;
lalrpop_mod!(
    #[allow(clippy::all)]
    pub grammar
);
