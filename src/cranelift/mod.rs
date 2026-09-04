//! Cranelift JIT backend: compiles an analysed Lift program to native code.
//!
//! `codegen` holds the driver and the per-function context (and documents
//! the ownership invariant the whole backend follows); the other modules
//! add `compile_*` methods to that context by topic. `runtime` lists the
//! runtime functions compiled code calls; `types` holds the small shared
//! value types.

mod types;

mod codegen;
pub use codegen::CodeGenerator;

pub(crate) mod runtime;

mod collections;
mod expressions;
mod functions;
mod structs;
mod variables;
