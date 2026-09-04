//! The read-only view of the type checker, for the backends.
//!
//! After [`super::analyze`] has run, every node's symbol indices and scopes
//! are recorded, so the type of any sub-expression can be re-derived by
//! running the same checker over it without writing anything. There is no
//! second inference implementation: this is a thin wrapper over
//! [`Checker`](super::typecheck::Checker) in resolved mode.

use super::typecheck::Checker;
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr};

/// The type of an already-analysed expression, or `None` if it has no value
/// (its type is `Unit`) or cannot be typed.
///
/// `scope` is only used to resolve type names that the expression itself does
/// not locate (an alias in an annotation, a method receiver's alias); the
/// backends pass 0, and a name not visible from `scope` is looked for in
/// every scope, innermost first.
pub fn determine_type_with_symbols(
    expression: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Option<DataType> {
    let mut expr = expression.clone();
    let mut checker = Checker::resolved(symbols);
    match checker.check(&mut expr, scope) {
        Ok(DataType::Unit) => None,
        Ok(data_type) => Some(data_type),
        Err(_) => None,
    }
}
