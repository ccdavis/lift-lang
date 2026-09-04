// Core Expression Type Checking
//
// Typing rules for the everyday expression forms: literals, unary and binary
// operators, variable references, `let` bindings, assignment, `output`, `len`,
// and indexing.
//
// Numeric operands mix freely (`Int` and `Flt` are compatible), but nothing
// else does — an `Unsolved` operand is an error rather than a wildcard, since
// Lift must resolve every type at compile time.

use super::typecheck::typecheck;
use super::{
    determine_type_with_symbols, resolve_type, types_compatible, types_compatible_with_resolution,
    CompileError,
};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, LiteralData, Operator, Span};

/// A literal's type is read straight off its payload. Shared by `Expr::Literal`
/// and `Expr::RuntimeData`, which differ only in provenance.
pub(crate) fn literal(l: &LiteralData) -> DataType {
    match l {
        LiteralData::Int(_) => DataType::Int,
        LiteralData::Str(_) => DataType::Str,
        LiteralData::Flt(_) => DataType::Flt,
        LiteralData::Bool(_) => DataType::Bool,
    }
}

/// Binary operators: arithmetic and comparison need numeric operands (`+` also
/// concatenates strings), logical operators need booleans, and `..` needs
/// integers.
pub(crate) fn binary_expr(
    left: &Expr,
    op: &Operator,
    right: &Expr,
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let left_type = typecheck(left, symbols, scope)?;
    let right_type = typecheck(right, symbols, scope)?;

    // Resolve type aliases to underlying types for comparison
    let left_type = if matches!(left_type, DataType::TypeRef(_)) {
        resolve_type(&left_type, symbols, scope)?
    } else {
        left_type
    };
    let right_type = if matches!(right_type, DataType::TypeRef(_)) {
        resolve_type(&right_type, symbols, scope)?
    } else {
        right_type
    };

    match op {
            // Arithmetic operators
            Operator::Add | Operator::Sub | Operator::Mul | Operator::Div => {
                // Check for unsolved types
                if matches!(left_type, DataType::Unsolved) || matches!(right_type, DataType::Unsolved) {
                    return Err(CompileError::typecheck(
                        "Cannot perform arithmetic on expressions with unknown types",
                        span,
                    ));
                }

                match (&left_type, &right_type) {
                    (DataType::Int, DataType::Int) => Ok(DataType::Int),
                    (DataType::Flt, DataType::Flt) => Ok(DataType::Flt),
                    (DataType::Int, DataType::Flt) | (DataType::Flt, DataType::Int) => Ok(DataType::Flt),
                    (DataType::Str, DataType::Str) if matches!(op, Operator::Add) => Ok(DataType::Str),
                    _ => Err(CompileError::typecheck(
                        &format!("Type mismatch in binary operation {op:?}: {left_type:?} and {right_type:?}"),
                        span,
                    )),
                }
            }
            // Comparison operators
            Operator::Gt | Operator::Lt | Operator::Gte | Operator::Lte => {
                if matches!(left_type, DataType::Unsolved) || matches!(right_type, DataType::Unsolved) {
                    return Err(CompileError::typecheck(
                        "Cannot compare expressions with unknown types",
                        span,
                    ));
                }

                match (&left_type, &right_type) {
                    (DataType::Int, DataType::Int) | (DataType::Flt, DataType::Flt) |
                    (DataType::Int, DataType::Flt) | (DataType::Flt, DataType::Int) => Ok(DataType::Bool),
                    _ => Err(CompileError::typecheck(
                        &format!("Cannot compare {left_type:?} and {right_type:?}"),
                        span,
                    )),
                }
            }
            // Equality operators
            Operator::Eq | Operator::Neq => {
                if types_compatible(&left_type, &right_type) {
                    Ok(DataType::Bool)
                } else {
                    Err(CompileError::typecheck(
                        &format!("Cannot compare {left_type:?} and {right_type:?} for equality"),
                        span,
                    ))
                }
            }
            // Logical operators
            Operator::And | Operator::Or => {
                match (&left_type, &right_type) {
                    (DataType::Bool, DataType::Bool) => Ok(DataType::Bool),
                    _ => Err(CompileError::typecheck(
                        &format!("Logical operators require boolean operands, got {left_type:?} and {right_type:?}"),
                        span,
                    )),
                }
            }
            Operator::Not => unreachable!("Not is a unary operator"),
            Operator::Range => {
                // Range operator requires integer operands
                if !matches!(&left_type, DataType::Int) || !matches!(&right_type, DataType::Int) {
                    return Err(CompileError::typecheck(
                        &format!("Range operator '..' requires integer operands: {left_type:?} .. {right_type:?}"),
                        span,
                    ));
                }
                // Return a Range type containing the range expression
                Ok(DataType::Range(Box::new(Expr::BinaryExpr {
                    left: Box::new(left.clone()),
                    op: Operator::Range,
                    right: Box::new(right.clone()),
                    span,
                })))
            }
        }
}

/// The only unary operator is `not`, which requires a boolean.
pub(crate) fn unary_expr(
    op: &Operator,
    expr: &Expr,
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let expr_type = typecheck(expr, symbols, scope)?;
    match op {
        Operator::Not => match expr_type {
            DataType::Bool => Ok(DataType::Bool),
            _ => Err(CompileError::typecheck(
                &format!("Not operator requires boolean operand, got {expr_type:?}"),
                span,
            )),
        },
        _ => Err(CompileError::typecheck(
            &format!("Invalid unary operator: {op:?}"),
            span,
        )),
    }
}

/// A variable reference: its type comes from the symbol table, and must be
/// resolved by now.
pub(crate) fn variable(
    name: &str,
    index: &(usize, usize),
    span: Span,
    symbols: &SymbolTable,
) -> Result<DataType, CompileError> {
    // Variables must have been defined before use
    if let Some(var_type) = symbols.get_symbol_type(index) {
        match var_type {
            DataType::Unsolved => Err(CompileError::typecheck(
                &format!(
                    "Cannot determine type of variable: {name}. Consider adding a type annotation."
                ),
                span,
            )),
            _ => Ok(var_type),
        }
    } else {
        Err(CompileError::name(
            &format!("Undefined variable: {name}"),
            span,
        ))
    }
}

/// `let x = v` / `let x: T = v` — with an annotation the value must be
/// compatible with it; without one the type is inferred from the value.
pub(crate) fn let_expr(
    var_name: &str,
    value: &Expr,
    data_type: &DataType,
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // If a type is specified, use it and check the value is compatible
    if !matches!(data_type, DataType::Unsolved) {
        // Resolve any TypeRef in the data_type
        let resolved_type = resolve_type(data_type, symbols, scope)?;

        // Special handling for empty collections with type annotations
        match value {
            Expr::ListLiteral { data, .. } if data.is_empty() => {
                // Empty list with type annotation is valid
                return Ok(resolved_type);
            }
            Expr::MapLiteral { data, .. } if data.is_empty() => {
                // Empty map with type annotation is valid
                return Ok(resolved_type);
            }
            _ => {
                // For non-empty values, check type compatibility; a mismatch
                // is reported at the value.
                let value_type = typecheck(value, symbols, scope)?;
                if !types_compatible_with_resolution(&resolved_type, &value_type, symbols, scope)? {
                    return Err(CompileError::typecheck(
                            &format!("Type annotation mismatch for {var_name}: expected {:?}, got {value_type:?}", resolved_type),
                            value.span(),
                        ));
                }
            }
        }
        Ok(resolved_type)
    } else {
        // No type annotation, must infer from value
        // First try to infer using determine_type_with_symbols which handles special cases
        if let Some(_inferred_type) = determine_type_with_symbols(value, symbols, scope) {
            // Then verify with full typecheck
            let value_type = typecheck(value, symbols, scope)?;
            if !matches!(value_type, DataType::Unsolved) {
                Ok(value_type)
            } else {
                Err(CompileError::typecheck(
                    &format!(
                        "Cannot infer type for '{var_name}'. Please provide a type annotation."
                    ),
                    span,
                ))
            }
        } else {
            // determine_type_with_symbols returned None, which means type cannot be inferred
            // This handles cases like if without else
            Err(CompileError::typecheck(
                &format!("Cannot infer type for '{var_name}'. Please provide a type annotation."),
                span,
            ))
        }
    }
}

/// `x := v` — the target must be a mutable binding and the value must be
/// compatible with its declared type.
pub(crate) fn assign(
    name: &str,
    value: &Expr,
    index: &(usize, usize),
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // Check if the variable is mutable
    if !symbols.is_mutable(index) {
        return Err(CompileError::typecheck(
                &format!("Cannot assign to immutable variable '{}'. Use 'let var' to declare mutable variables.", name),
                span,
            ));
    }

    // A type mismatch is reported at the value being assigned.
    let value_type = typecheck(value, symbols, scope)?;
    if let Some(var_type) = symbols.get_symbol_type(index) {
        if types_compatible(&var_type, &value_type) {
            Ok(value_type)
        } else {
            Err(CompileError::typecheck(
                &format!("Cannot assign {value_type:?} to variable {name} of type {var_type:?}"),
                value.span(),
            ))
        }
    } else {
        Err(CompileError::name(
            &format!("Undefined variable: {name}"),
            span,
        ))
    }
}

/// `output(a, b)` — checks each argument; produces no value.
pub(crate) fn output(
    data: &[Expr],
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // Type check all output expressions
    for expr in data {
        typecheck(expr, symbols, scope)?;
    }
    Ok(DataType::Unsolved)
}

/// `len(x)` — defined for strings, lists, and maps; always yields `Int`.
pub(crate) fn len(
    expr: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let expr_type = typecheck(expr, symbols, scope)?;

    // Resolve TypeRef to underlying type if needed
    let resolved_type = if matches!(&expr_type, DataType::TypeRef(_)) {
        resolve_type(&expr_type, symbols, scope)?
    } else {
        expr_type
    };

    // len() works on Str, List, and Map types
    match resolved_type {
        DataType::Str | DataType::List { .. } | DataType::Map { .. } => Ok(DataType::Int),
        _ => Err(CompileError::typecheck(
            &format!(
                "len() requires Str, List, or Map argument, found {:?}",
                resolved_type
            ),
            expr.span(),
        )),
    }
}

/// `xs[i]` — a list indexed by `Int` yields its element type; a map indexed by
/// its key type yields its value type.
pub(crate) fn index(
    expr: &Expr,
    index: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let expr_type = typecheck(expr, symbols, scope)?;
    let index_type = typecheck(index, symbols, scope)?;

    // Handle different collection types
    match expr_type {
        DataType::List { element_type } => {
            // For lists, index must be Int
            if index_type != DataType::Int {
                return Err(CompileError::typecheck(
                    &format!("List index must be of type Int, found {:?}", index_type),
                    index.span(),
                ));
            }
            Ok(*element_type)
        }
        DataType::Map {
            key_type,
            value_type,
        } => {
            // For maps, index must match key type
            if index_type != *key_type {
                return Err(CompileError::typecheck(
                    &format!(
                        "Map key must be of type {:?}, found {:?}",
                        key_type, index_type
                    ),
                    index.span(),
                ));
            }
            // Maps can only have Int, Str, or Bool keys (not Float)
            match &index_type {
                DataType::Int | DataType::Str | DataType::Bool => Ok(*value_type),
                DataType::Flt => Err(CompileError::typecheck(
                    "Map keys cannot be of type Flt",
                    index.span(),
                )),
                _ => Err(CompileError::typecheck(
                    &format!("Invalid map key type: {:?}", index_type),
                    index.span(),
                )),
            }
        }
        _ => Err(CompileError::typecheck(
            &format!(
                "Cannot index into type {:?}, only List and Map types can be indexed",
                expr_type
            ),
            expr.span(),
        )),
    }
}
