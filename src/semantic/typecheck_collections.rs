// Collection Type Checking
//
// Typing rules for list, map, and range literals, plus their runtime
// counterparts. Element and key/value types are inferred from the literal's
// contents when no annotation is present; empty collections have nothing to
// infer from and so require one.

use super::typecheck::typecheck;
use super::{types_compatible, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, KeyData, LiteralData, Span};

/// `[a, b, c]` — every element must have a type compatible with the first.
pub(crate) fn list_literal(
    data_type: &DataType,
    data: &[Expr],
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let Some((first, rest)) = data.split_first() else {
        // Empty lists need explicit type annotation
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

    // Every element must be compatible with the first; report at the odd one out.
    let first_type = typecheck(first, symbols, scope)?;
    for elem in rest {
        let elem_type = typecheck(elem, symbols, scope)?;
        if !types_compatible(&first_type, &elem_type) {
            return Err(CompileError::typecheck(
                &format!(
                    "List elements must have compatible types, found {first_type:?} and {elem_type:?}"
                ),
                elem.span(),
            ));
        }
    }

    Ok(DataType::List {
        element_type: Box::new(first_type),
    })
}

/// A list value produced by the interpreter; its element type is already known.
pub(crate) fn runtime_list(data_type: &DataType) -> Result<DataType, CompileError> {
    Ok(DataType::List {
        element_type: Box::new(data_type.clone()),
    })
}

/// `#{k: v, …}` — key type comes from the first key, value type from the first
/// value, and every remaining value must be compatible with it.
pub(crate) fn map_literal(
    key_type: &DataType,
    value_type: &DataType,
    data: &[(KeyData, Expr)],
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // Infer key type if not specified
    let actual_key_type = if !matches!(key_type, DataType::Unsolved) {
        key_type.clone()
    } else if !data.is_empty() {
        // Determine key type from first entry
        match &data[0].0 {
            KeyData::Int(_) => DataType::Int,
            KeyData::Str(_) => DataType::Str,
            KeyData::Bool(_) => DataType::Bool,
        }
    } else {
        return Err(CompileError::typecheck(
            "Cannot infer key type for empty map. Please provide a type annotation.",
            span,
        ));
    };

    // Infer value type if not specified
    let actual_value_type = if !matches!(value_type, DataType::Unsolved) {
        value_type.clone()
    } else if let Some((_, first_value)) = data.first() {
        typecheck(first_value, symbols, scope)?
    } else {
        return Err(CompileError::typecheck(
            "Cannot infer value type for empty map. Please provide a type annotation.",
            span,
        ));
    };

    // Check all values match the inferred type; report at the offending value.
    for (_key, value) in data {
        let value_type_actual = typecheck(value, symbols, scope)?;
        if !types_compatible(&actual_value_type, &value_type_actual) {
            return Err(CompileError::typecheck(
                &format!(
                    "Map value type mismatch: expected {:?}, got {:?}",
                    actual_value_type, value_type_actual
                ),
                value.span(),
            ));
        }
    }

    Ok(DataType::Map {
        key_type: Box::new(actual_key_type),
        value_type: Box::new(actual_value_type),
    })
}

/// A map value produced by the interpreter; its key/value types are known.
pub(crate) fn runtime_map(
    key_type: &DataType,
    value_type: &DataType,
) -> Result<DataType, CompileError> {
    Ok(DataType::Map {
        key_type: Box::new(key_type.clone()),
        value_type: Box::new(value_type.clone()),
    })
}

/// `start..end` — range literals are integer-bounded.
pub(crate) fn range(
    start: &LiteralData,
    end: &LiteralData,
    span: Span,
) -> Result<DataType, CompileError> {
    match (start, end) {
        (LiteralData::Int(_), LiteralData::Int(_)) => Ok(DataType::Range(Box::new(Expr::Range {
            start: start.clone(),
            end: end.clone(),
            span,
        }))),
        _ => Err(CompileError::typecheck(
            "Range literals must have integer bounds",
            span,
        )),
    }
}
