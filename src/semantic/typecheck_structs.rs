// Struct Type Checking
//
// Typing rules for struct literals, field access, and field assignment, plus
// `type` definitions.
//
// A struct value's static type is a `TypeRef(name)`; the field list lives in
// the symbol table under that name, so most of the work here is resolving the
// reference before looking a field up.

use super::typecheck::typecheck;
use super::{resolve_type, types_compatible, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr};

/// `Point(x: 1, y: 2)` — every declared field must be supplied exactly once
/// with a compatible type, and no undeclared fields may appear.
pub(crate) fn struct_literal(
    type_name: &str,
    fields: &[(String, Expr)],
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // Look up the struct type definition
    let struct_def = symbols.lookup_type(type_name, scope).ok_or_else(|| {
        CompileError::name(&format!("Unknown struct type: {}", type_name), (0, 0))
    })?;

    // Extract field definitions from the struct type
    let expected_fields = match struct_def {
        DataType::Struct(def) => def.fields,
        _ => {
            return Err(CompileError::typecheck(
                &format!("{} is not a struct type", type_name),
                (0, 0),
            ))
        }
    };

    // Build a map of field names to their expected types. Entries are removed
    // as they're supplied, so whatever remains is a missing field.
    let mut expected_field_map: std::collections::HashMap<String, DataType> = expected_fields
        .iter()
        .map(|param| (param.name.clone(), param.data_type.clone()))
        .collect();

    // Check that all provided fields exist and have correct types
    for (field_name, field_value) in fields {
        if let Some(expected_type) = expected_field_map.remove(field_name) {
            // Type check the field value
            let actual_type = typecheck(field_value, symbols, scope)?;

            // Resolve type aliases for comparison
            let resolved_expected = if matches!(&expected_type, DataType::TypeRef(_)) {
                resolve_type(&expected_type, symbols, scope)?
            } else {
                expected_type.clone()
            };
            let resolved_actual = if matches!(&actual_type, DataType::TypeRef(_)) {
                resolve_type(&actual_type, symbols, scope)?
            } else {
                actual_type.clone()
            };

            if !types_compatible(&resolved_expected, &resolved_actual) {
                return Err(CompileError::typecheck(
                    &format!(
                        "Field '{}' in struct '{}' has wrong type: expected {:?}, got {:?}",
                        field_name, type_name, expected_type, actual_type
                    ),
                    (0, 0),
                ));
            }
        } else {
            return Err(CompileError::typecheck(
                &format!("Struct '{}' has no field named '{}'", type_name, field_name),
                (0, 0),
            ));
        }
    }

    // Check that all required fields were provided
    if !expected_field_map.is_empty() {
        let missing_fields: Vec<_> = expected_field_map.keys().collect();
        return Err(CompileError::typecheck(
            &format!(
                "Struct '{}' is missing required fields: {:?}",
                type_name, missing_fields
            ),
            (0, 0),
        ));
    }

    // Return the struct type
    Ok(DataType::TypeRef(type_name.to_string()))
}

/// A struct value produced by the interpreter; its type is already determined.
pub(crate) fn runtime_struct(type_name: &str) -> Result<DataType, CompileError> {
    Ok(DataType::TypeRef(type_name.to_string()))
}

/// `s.field` — resolves the receiver to a struct definition and yields the
/// field's declared type.
pub(crate) fn field_access(
    expr: &Expr,
    field_name: &str,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // 1. Type check the expression
    let expr_type = typecheck(expr, symbols, scope)?;

    // 2. Resolve if it's a TypeRef
    let resolved_type = if matches!(&expr_type, DataType::TypeRef(_)) {
        resolve_type(&expr_type, symbols, scope)?
    } else {
        expr_type.clone()
    };

    // 3. Verify it's a struct and get field type
    match resolved_type {
        DataType::Struct(def) => {
            // 4. Find the field and return its type
            def.fields
                .iter()
                .find(|p| p.name == *field_name)
                .map(|p| p.data_type.clone())
                .ok_or_else(|| {
                    CompileError::typecheck(
                        &format!("Struct has no field '{}'", field_name),
                        (0, 0),
                    )
                })
        }
        _ => Err(CompileError::typecheck(
            &format!(
                "Cannot access field '{}' on non-struct type {:?}",
                field_name, expr_type
            ),
            (0, 0),
        )),
    }
}

/// `s.field := v` — requires a mutable receiver and a value compatible with the
/// field's declared type. Yields no value.
pub(crate) fn field_assign(
    expr: &Expr,
    field_name: &str,
    value: &Expr,
    index: &(usize, usize),
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // 1. Check if the struct variable is mutable
    if !symbols.is_mutable(index) {
        return Err(CompileError::typecheck(
            "Cannot assign to field of immutable struct. Use 'let var' to declare mutable structs.",
            (0, 0),
        ));
    }

    // 2. Get the struct type
    let struct_type = typecheck(expr, symbols, scope)?;

    // 3. Resolve TypeRef to get actual struct definition
    let resolved_type = if matches!(&struct_type, DataType::TypeRef(_)) {
        resolve_type(&struct_type, symbols, scope)?
    } else {
        struct_type.clone()
    };

    // 4. Verify it's a struct and get field type
    let field_type = match resolved_type {
        DataType::Struct(def) => def
            .fields
            .iter()
            .find(|p| p.name == *field_name)
            .map(|p| p.data_type.clone())
            .ok_or_else(|| {
                CompileError::typecheck(&format!("Struct has no field '{}'", field_name), (0, 0))
            })?,
        _ => {
            return Err(CompileError::typecheck(
                &format!(
                    "Cannot assign to field '{}' on non-struct type {:?}",
                    field_name, struct_type
                ),
                (0, 0),
            ))
        }
    };

    // 5. Type check the value
    let value_type = typecheck(value, symbols, scope)?;

    // 6. Resolve and check compatibility
    let resolved_field_type = if matches!(&field_type, DataType::TypeRef(_)) {
        resolve_type(&field_type, symbols, scope)?
    } else {
        field_type.clone()
    };
    let resolved_value_type = if matches!(&value_type, DataType::TypeRef(_)) {
        resolve_type(&value_type, symbols, scope)?
    } else {
        value_type.clone()
    };

    if !types_compatible(&resolved_field_type, &resolved_value_type) {
        return Err(CompileError::typecheck(
            &format!(
                "Cannot assign {:?} to field '{}' of type {:?}",
                value_type, field_name, field_type
            ),
            (0, 0),
        ));
    }

    // Field assignment returns Unit
    Ok(DataType::Unsolved)
}

/// `type Name = …` — the definition was recorded during symbol processing, so
/// there is nothing left to check and no value produced.
pub(crate) fn define_type() -> Result<DataType, CompileError> {
    Ok(DataType::Unsolved)
}
