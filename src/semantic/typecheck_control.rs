// Control Flow Type Checking
//
// Typing rules for the constructs that direct execution — `if`, `while`,
// blocks, the program root, `return` and `match`.
//
// Lift is expression-based, so these all produce values: a block's type is its
// last expression's, and both arms of an `if` must agree. Loops are the
// exception — `while` has no meaningful value and types as `Unsolved`.

use super::typecheck::typecheck;
use super::{resolve_type, types_compatible, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, Span};

/// `if cond { … } else { … }` — the condition must be boolean and both
/// branches must have compatible types, since the `if` yields one of them.
pub(crate) fn if_expr(
    cond: &Expr,
    then: &Expr,
    final_else: &Expr,
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let cond_type = typecheck(cond, symbols, scope)?;
    if !matches!(cond_type, DataType::Bool) {
        return Err(CompileError::typecheck(
            &format!("If condition must be boolean, got {cond_type:?}"),
            cond.span(),
        ));
    }

    let then_type = typecheck(then, symbols, scope)?;
    let else_type = typecheck(final_else, symbols, scope)?;

    // Resolve TypeRefs for comparison
    let resolved_then = if matches!(&then_type, DataType::TypeRef(_)) {
        resolve_type(&then_type, symbols, scope)?
    } else {
        then_type.clone()
    };
    let resolved_else = if matches!(&else_type, DataType::TypeRef(_)) {
        resolve_type(&else_type, symbols, scope)?
    } else {
        else_type.clone()
    };

    if types_compatible(&resolved_then, &resolved_else) {
        // Return the then_type (which may be a TypeRef) for better error messages
        Ok(then_type)
    } else {
        Err(CompileError::typecheck(
            &format!("If branches must have compatible types, got {then_type:?} and {else_type:?}"),
            span,
        ))
    }
}

/// `while cond { … }` — the condition must be boolean. The body is checked but
/// its type discarded: loops don't yield a value.
pub(crate) fn while_expr(
    cond: &Expr,
    body: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let cond_type = typecheck(cond, symbols, scope)?;
    if !matches!(cond_type, DataType::Bool) {
        return Err(CompileError::typecheck(
            &format!("While condition must be boolean, got {cond_type:?}"),
            cond.span(),
        ));
    }
    typecheck(body, symbols, scope)?;
    Ok(DataType::Unsolved) // While loops don't return a meaningful value
}

/// `{ a; b; c }` — every expression is checked; the block's type is `c`'s.
/// Note the body is checked in the block's own `environment` scope, not the
/// caller's.
pub(crate) fn block(
    body: &[Expr],
    environment: usize,
    symbols: &SymbolTable,
) -> Result<DataType, CompileError> {
    if body.is_empty() {
        Ok(DataType::Unsolved)
    } else {
        // Type check all expressions. Errors raised without a location (by the
        // symbol table or type resolver, which have no node) are placed at the
        // statement that triggered them.
        for expr in &body[..body.len() - 1] {
            typecheck(expr, symbols, environment).map_err(|e| e.or_span(expr.span()))?;
        }
        // Return the type of the last expression
        let last = &body[body.len() - 1];
        typecheck(last, symbols, environment).map_err(|e| e.or_span(last.span()))
    }
}

/// The program root: check every top-level expression. Unlike a block, the
/// program as a whole has no value.
pub(crate) fn program(
    body: &[Expr],
    environment: usize,
    symbols: &SymbolTable,
) -> Result<DataType, CompileError> {
    for expr in body {
        typecheck(expr, symbols, environment).map_err(|e| e.or_span(expr.span()))?;
    }
    Ok(DataType::Unsolved)
}

/// `return e` — types as the expression it returns.
pub(crate) fn return_expr(
    expr: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    typecheck(expr, symbols, scope)
}

/// `match` is parsed and represented but not yet type checked.
pub(crate) fn match_expr() -> Result<DataType, CompileError> {
    Ok(DataType::Unsolved) // TODO: Implement match type checking
}
