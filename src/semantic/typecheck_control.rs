//! Control flow rules: `if` and `while`. (Blocks and the program root live
//! with the checker itself, since they drive statement-level error
//! collection.)
//!
//! Lift is expression-based: an `if` with both branches yields one of them,
//! so the branches must agree. An `if` without `else` and a `while` have no
//! value: their type is `Unit`.

use super::typecheck::{result_span, Checker};
use super::CompileError;
use crate::syntax::{DataType, Expr, Span};

impl Checker<'_> {
    /// `if cond { … } else { … }` — the condition must be boolean and both
    /// branches must have compatible types. Without an `else`, the `then`
    /// branch must not produce a value.
    pub(crate) fn if_expr(
        &mut self,
        cond: &mut Expr,
        then: &mut Expr,
        final_else: &mut Expr,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        self.condition(cond, "If", scope)?;

        let then_type = self.check(then, scope)?;
        if matches!(final_else, Expr::Unit) {
            if !matches!(self.resolve(&then_type, scope, span)?, DataType::Unit) {
                return Err(CompileError::typecheck(
                    "an `if` without `else` cannot produce a value; add an `else` branch",
                    span,
                ));
            }
            return Ok(DataType::Unit);
        }

        let else_type = self.check(final_else, scope)?;
        self.compatible(
            &then_type,
            &else_type,
            scope,
            result_span(final_else),
            "If branches must have compatible types",
        )?;
        Ok(then_type)
    }

    /// `while cond { … }` — the condition must be boolean; the body is
    /// checked but its value discarded.
    pub(crate) fn while_expr(
        &mut self,
        cond: &mut Expr,
        body: &mut Expr,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        self.condition(cond, "While", scope)?;
        self.check(body, scope)?;
        Ok(DataType::Unit)
    }

    fn condition(
        &mut self,
        cond: &mut Expr,
        construct: &str,
        scope: usize,
    ) -> Result<(), CompileError> {
        let cond_type = self.check(cond, scope)?;
        if matches!(
            self.resolve(&cond_type, scope, cond.span())?,
            DataType::Bool
        ) {
            Ok(())
        } else {
            Err(CompileError::typecheck(
                &format!("{construct} condition must be boolean, got {cond_type}"),
                cond.span(),
            ))
        }
    }
}
