//! Struct rules: literals, field access and field assignment.
//!
//! A struct value's static type is `TypeRef(name)`; the field list lives in
//! the symbol table under that name. Struct types are nominal: a `P` is never
//! a `Q`, however alike their fields.

use super::typecheck::Checker;
use super::CompileError;
use crate::syntax::{DataType, Expr, KeywordArg, Span, StructDef};

impl Checker<'_> {
    /// The definition of struct `type_name` as seen from `scope`.
    fn struct_def(
        &self,
        type_name: &str,
        scope: usize,
        span: Span,
    ) -> Result<StructDef, CompileError> {
        match self.resolve(&DataType::TypeRef(type_name.to_string()), scope, span)? {
            DataType::Struct(def) => Ok(*def),
            _ => Err(CompileError::typecheck(
                &format!("{type_name} is not a struct type"),
                span,
            )),
        }
    }

    /// Check the field values of a struct literal, in source order, then
    /// bind each to the field of that name: unknown, duplicate and missing
    /// fields are errors, and each value must be compatible with its field.
    pub(crate) fn struct_fields(
        &mut self,
        type_name: &str,
        fields: &mut [KeywordArg],
        span: Span,
        scope: usize,
    ) -> Result<(), CompileError> {
        let def = self.struct_def(type_name, scope, span)?;
        let value_types: Vec<DataType> = fields
            .iter_mut()
            .map(|field| self.check(&mut field.value, scope))
            .collect::<Result<_, _>>()?;

        let mut seen: Vec<&str> = Vec::new();
        for (field, value_type) in fields.iter().zip(&value_types) {
            let Some(declared) = def.fields.iter().find(|p| p.name == field.name) else {
                return Err(CompileError::name(
                    &format!("struct '{type_name}' has no field named '{}'", field.name),
                    field.span,
                ));
            };
            if seen.contains(&field.name.as_str()) {
                return Err(CompileError::structure(
                    &format!("field '{}' given more than once", field.name),
                    field.span,
                ));
            }
            seen.push(&field.name);
            if matches!(value_type, DataType::Unit) {
                return Err(CompileError::typecheck(
                    &format!(
                        "field '{}' of struct '{type_name}' has no value (type Unit)",
                        field.name
                    ),
                    field.value.span(),
                ));
            }
            self.compatible(
                &declared.data_type,
                value_type,
                scope,
                field.value.span(),
                &format!(
                    "type mismatch for field '{}' of struct '{type_name}'",
                    field.name
                ),
            )?;
        }

        let missing: Vec<String> = def
            .fields
            .iter()
            .filter(|p| !seen.contains(&p.name.as_str()))
            .map(|p| format!("'{}'", p.name))
            .collect();
        match missing.len() {
            0 => Ok(()),
            1 => Err(CompileError::structure(
                &format!("missing field {} for struct '{type_name}'", missing[0]),
                span,
            )),
            _ => Err(CompileError::structure(
                &format!(
                    "missing fields {} for struct '{type_name}'",
                    missing.join(", ")
                ),
                span,
            )),
        }
    }

    /// `Point(x: 1, y: 2)` as an already-rewritten `StructLiteral` node (the
    /// resolving pass rewrites the `Call` and checks it in `call`; this is
    /// the read-only re-derivation).
    pub(crate) fn struct_literal(
        &mut self,
        type_name: &str,
        fields: &mut [(String, Expr)],
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let mut args: Vec<KeywordArg> = fields
            .iter()
            .map(|(name, value)| KeywordArg {
                name: name.clone(),
                span: value.span(),
                value: value.clone(),
            })
            .collect();
        self.struct_fields(type_name, &mut args, span, scope)?;
        Ok(DataType::TypeRef(type_name.to_string()))
    }

    /// `s.field` — yields the field's declared type.
    pub(crate) fn field_access(
        &mut self,
        expr: &mut Expr,
        field_name: &str,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let expr_type = self.check(expr, scope)?;
        match self.resolve(&expr_type, scope, expr.span())? {
            DataType::Struct(def) => def
                .fields
                .iter()
                .find(|p| p.name == field_name)
                .map(|p| p.data_type.clone())
                .ok_or_else(|| {
                    CompileError::name(
                        &format!("struct '{}' has no field '{field_name}'", def.name),
                        span,
                    )
                }),
            _ => Err(CompileError::typecheck(
                &format!("Cannot access field '{field_name}' on a value of type {expr_type}"),
                span,
            )),
        }
    }

    /// `s.field := v` — `s` must be a mutable variable holding a struct, and
    /// `v` must be compatible with the field's declared type. Has no value.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field_assign(
        &mut self,
        expr: &mut Expr,
        field_name: &str,
        value: &mut Expr,
        index: &mut (usize, usize),
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let struct_type = self.check(expr, scope)?;
        let Expr::Variable {
            index: var_index, ..
        } = &*expr
        else {
            return Err(CompileError::typecheck(
                "Field assignment target must be a variable",
                span,
            ));
        };
        *index = *var_index;
        if !self.symbols().is_mutable(index) {
            return Err(CompileError::typecheck(
                "Cannot assign to field of immutable struct. \
                 Use 'let var' to declare mutable structs.",
                span,
            ));
        }

        let field_type = match self.resolve(&struct_type, scope, expr.span())? {
            DataType::Struct(def) => def
                .fields
                .iter()
                .find(|p| p.name == field_name)
                .map(|p| p.data_type.clone())
                .ok_or_else(|| {
                    CompileError::name(
                        &format!("struct '{}' has no field '{field_name}'", def.name),
                        span,
                    )
                })?,
            _ => {
                return Err(CompileError::typecheck(
                    &format!(
                        "Cannot assign to field '{field_name}' on a value of type {struct_type}"
                    ),
                    span,
                ))
            }
        };

        let value_type = self.check(value, scope)?;
        if matches!(value_type, DataType::Unit) {
            return Err(CompileError::typecheck(
                &format!("cannot assign a value of type Unit to field '{field_name}'"),
                value.span(),
            ));
        }
        self.compatible(
            &field_type,
            &value_type,
            scope,
            value.span(),
            &format!("cannot assign to field '{field_name}'"),
        )?;
        Ok(DataType::Unit)
    }
}
