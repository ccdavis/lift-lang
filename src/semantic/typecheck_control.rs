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
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn for_expr(
        &mut self,
        name: &str,
        source: &mut Expr,
        body: &mut Expr,
        index: &mut (usize, usize),
        element_type: &mut DataType,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let source_type = self.check(source, scope)?;
        let element = match self.resolve(&source_type, scope, span)? {
            DataType::List { element_type } | DataType::Set { element_type } => *element_type,
            DataType::Map { key_type, .. } => *key_type,
            DataType::Range => {
                if let Ok(s) =
                    super::set_checking::domain(source, self.symbols(), scope, &mut Vec::new())
                {
                    DataType::IntSubset(s)
                } else {
                    DataType::Int
                }
            }
            _ => {
                return Err(CompileError::typecheck(
                    "for requires a list, map, range or set",
                    source.span(),
                ))
            }
        };
        if self.is_resolving() {
            *element_type = element.clone();
            let symbols = self.symbols_mut().expect("resolving");
            let env = symbols.create_scope(Some(scope));
            let binding = Expr::Let {
                var_name: name.to_owned(),
                index: (0, 0),
                data_type: element.clone(),
                value: Box::new(Expr::Unit),
                mutable: false,
                span,
            };
            let slot = symbols.add_symbol(name, binding, env)?;
            *index = (env, slot);
        }
        self.check(body, index.0)?;
        Ok(DataType::Unit)
    }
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

        let then_type = self.refined_branch(then, cond, scope, true)?;
        if matches!(final_else, Expr::Unit) {
            if !matches!(self.resolve(&then_type, scope, span)?, DataType::Unit) {
                return Err(CompileError::typecheck(
                    "an `if` without `else` cannot produce a value; add an `else` branch",
                    span,
                ));
            }
            return Ok(DataType::Unit);
        }

        let else_type = self.refined_branch(final_else, cond, scope, false)?;
        if then_type != else_type {
            let a = self.resolve(&then_type, scope, span)?;
            let b = self.resolve(&else_type, scope, span)?;
            if matches!(a, DataType::IntSubset(_)) || matches!(b, DataType::IntSubset(_)) {
                if let (Some(a), Some(b)) = (
                    self.possible_ints(then, &then_type, scope, 0),
                    self.possible_ints(final_else, &else_type, scope, 0),
                ) {
                    return Ok(DataType::IntSubset(a.union(&b)));
                }
            }
            if let Some(joined) = super::set_checking::integer_join(
                &self.resolve(&then_type, scope, span)?,
                &self.resolve(&else_type, scope, span)?,
            ) {
                return Ok(joined);
            }
        }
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
