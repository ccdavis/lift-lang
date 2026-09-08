//! Collection literal rules: lists, maps and ranges.
//!
//! Element and key/value types are inferred from the first element and
//! recorded in the node; every other element must be compatible with it. An
//! empty literal has nothing to infer from, so it needs an annotation on the
//! `let` that binds it (which seeds the node's types before it is checked).

use super::typecheck::{literal_type, Checker};
use super::CompileError;
use crate::syntax::{DataType, Expr, KeyData, LiteralData, Span};

impl Checker<'_> {
    /// `[a, b, c]` — every element must be compatible with the first.
    pub(crate) fn list_literal(
        &mut self,
        data_type: &mut DataType,
        data: &mut [Expr],
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let Some((first, rest)) = data.split_first_mut() else {
            if matches!(data_type, DataType::Unsolved) {
                return Err(CompileError::typecheck(
                    "Cannot infer type for empty list. Please provide a type annotation.",
                    span,
                ));
            }
            return Ok(DataType::List {
                element_type: Box::new(data_type.clone()),
            });
        };

        let mut element_type = self.check(first, scope)?;
        if matches!(element_type, DataType::Unit) {
            return Err(CompileError::typecheck(
                "a list element cannot be a value of type Unit",
                first.span(),
            ));
        }
        for elem in rest {
            let elem_type = self.check(elem, scope)?;
            if element_type != elem_type {
                if let Some(joined) = super::set_checking::integer_join(
                    &self.resolve(&element_type, scope, span)?,
                    &self.resolve(&elem_type, scope, span)?,
                ) {
                    element_type = joined;
                    continue;
                }
            }
            self.compatible(
                &element_type,
                &elem_type,
                scope,
                elem.span(),
                "List elements must have compatible types",
            )?;
        }

        if self.is_resolving() {
            *data_type = element_type.clone();
        }
        Ok(DataType::List {
            element_type: Box::new(element_type),
        })
    }

    /// `#{k: v, …}` — the key type comes from the first key, the value type
    /// from the first value, and every other value must be compatible with it.
    pub(crate) fn map_literal(
        &mut self,
        key_type: &mut DataType,
        value_type: &mut DataType,
        data: &mut [(KeyData, Expr)],
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let Some(((first_key, first_value), rest)) = data.split_first_mut() else {
            if matches!(key_type, DataType::Unsolved) || matches!(value_type, DataType::Unsolved) {
                return Err(CompileError::typecheck(
                    "Cannot infer type for empty map. Please provide a type annotation.",
                    span,
                ));
            }
            return Ok(DataType::Map {
                key_type: Box::new(key_type.clone()),
                value_type: Box::new(value_type.clone()),
            });
        };

        let inferred_key = literal_type(&LiteralData::from(first_key.clone()));
        let inferred_value = self.check(first_value, scope)?;
        if matches!(inferred_value, DataType::Unit) {
            return Err(CompileError::typecheck(
                "a map value cannot be a value of type Unit",
                first_value.span(),
            ));
        }
        for (key, value) in rest {
            let actual_key = literal_type(&LiteralData::from(key.clone()));
            self.compatible(
                &inferred_key,
                &actual_key,
                scope,
                span,
                "Map keys must have compatible types",
            )?;
            let actual = self.check(value, scope)?;
            self.compatible(
                &inferred_value,
                &actual,
                scope,
                value.span(),
                "Map value type mismatch",
            )?;
        }

        if self.is_resolving() {
            *key_type = inferred_key.clone();
            *value_type = inferred_value.clone();
        }
        Ok(DataType::Map {
            key_type: Box::new(inferred_key),
            value_type: Box::new(inferred_value),
        })
    }
}
