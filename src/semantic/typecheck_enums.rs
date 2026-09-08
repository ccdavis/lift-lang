//! Nominal enums, variant construction, and exhaustive pattern matching.

use std::collections::HashSet;

use super::typecheck::{result_span, Checker};
use super::CompileError;
use crate::syntax::{DataType, EnumDef, Expr, MatchArm, Span};

impl Checker<'_> {
    fn enum_def(&self, type_name: &str, scope: usize, span: Span) -> Result<EnumDef, CompileError> {
        match self.resolve(&DataType::TypeRef(type_name.to_string()), scope, span)? {
            DataType::Enum(def) => Ok(*def),
            _ => Err(CompileError::typecheck(
                &format!("{type_name} is not an enum type"),
                span,
            )),
        }
    }

    /// Turn `Result.Ok(value: 1)`, initially parsed as a method call on the
    /// apparent variable `Result`, into an enum constructor. A real value
    /// named `Result` wins over the type namespace.
    pub(crate) fn rewrite_enum_constructor(
        &mut self,
        expr: &mut Expr,
        scope: usize,
    ) -> Result<(), CompileError> {
        let Expr::MethodCall {
            receiver,
            method_name,
            args,
            span,
            ..
        } = expr
        else {
            return Ok(());
        };
        let Expr::Variable {
            name: type_name, ..
        } = &**receiver
        else {
            return Ok(());
        };
        if self
            .symbols()
            .find_index_reachable_from(type_name, scope)
            .is_some()
            || self.symbols().lookup_type(type_name, scope).is_none()
        {
            return Ok(());
        }
        if !matches!(
            self.resolve(&DataType::TypeRef(type_name.clone()), scope, *span)?,
            DataType::Enum(_)
        ) {
            return Ok(());
        }

        let type_name = type_name.clone();
        let variant_name = method_name.clone();
        let span = *span;
        let fields = std::mem::take(args)
            .into_iter()
            .map(|arg| (arg.name, arg.value))
            .collect();
        *expr = Expr::EnumLiteral {
            type_name,
            variant_name,
            fields,
            span,
        };
        Ok(())
    }

    pub(crate) fn enum_literal(
        &mut self,
        type_name: &str,
        variant_name: &str,
        fields: &mut [(String, Expr)],
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let def = self.enum_def(type_name, scope, span)?;
        let variant = def
            .variants
            .iter()
            .find(|v| v.name == variant_name)
            .ok_or_else(|| {
                CompileError::name(
                    &format!("enum '{type_name}' has no variant '{variant_name}'"),
                    span,
                )
            })?;

        let mut seen = HashSet::new();
        for (name, value) in fields.iter_mut() {
            let declared = variant
                .fields
                .iter()
                .find(|p| p.name == *name)
                .ok_or_else(|| {
                    CompileError::name(
                        &format!("variant '{type_name}.{variant_name}' has no field '{name}'"),
                        value.span(),
                    )
                })?;
            if !seen.insert(name.clone()) {
                return Err(CompileError::structure(
                    &format!("field '{name}' given more than once"),
                    value.span(),
                ));
            }
            let actual = self.check(value, scope)?;
            if matches!(actual, DataType::Unit) {
                return Err(CompileError::typecheck(
                    &format!("field '{name}' has no value (type Unit)"),
                    value.span(),
                ));
            }
            self.compatible_value(
                &declared.data_type,
                &actual,
                scope,
                value,
                &format!("type mismatch for field '{name}' of '{type_name}.{variant_name}'"),
            )?;
        }

        let missing: Vec<&str> = variant
            .fields
            .iter()
            .filter(|p| !seen.contains(&p.name))
            .map(|p| p.name.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(CompileError::structure(
                &format!(
                    "missing {} for variant '{type_name}.{variant_name}': {}",
                    if missing.len() == 1 {
                        "field"
                    } else {
                        "fields"
                    },
                    missing.join(", ")
                ),
                span,
            ));
        }
        Ok(DataType::TypeRef(type_name.to_string()))
    }

    pub(crate) fn match_expr(
        &mut self,
        value: &mut Expr,
        arms: &mut [MatchArm],
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let value_type = self.check(value, scope)?;
        let DataType::Enum(def) = self.resolve(&value_type, scope, value.span())? else {
            return Err(CompileError::typecheck(
                &format!("match requires an enum value, got {value_type}"),
                value.span(),
            ));
        };
        if arms.is_empty() {
            return Err(CompileError::structure(
                "match must have at least one arm",
                span,
            ));
        }

        let mut seen_variants = HashSet::new();
        let mut result_type: Option<DataType> = None;
        for arm in arms.iter_mut() {
            let variant = def
                .variants
                .iter()
                .find(|v| v.name == arm.variant_name)
                .ok_or_else(|| {
                    CompileError::name(
                        &format!("enum '{}' has no variant '{}'", def.name, arm.variant_name),
                        arm.span,
                    )
                })?;
            if !seen_variants.insert(arm.variant_name.clone()) {
                return Err(CompileError::structure(
                    &format!("variant '{}' matched more than once", arm.variant_name),
                    arm.span,
                ));
            }
            if arm.bindings.len() != variant.fields.len() {
                return Err(CompileError::structure(
                    &format!(
                        "variant '{}.{}' carries {} field{}, but this arm binds {}",
                        def.name,
                        variant.name,
                        variant.fields.len(),
                        if variant.fields.len() == 1 { "" } else { "s" },
                        arm.bindings.len()
                    ),
                    arm.span,
                ));
            }

            let mut seen_bindings = HashSet::new();
            for name in &arm.bindings {
                if !seen_bindings.insert(name.as_str()) {
                    return Err(CompileError::structure(
                        &format!("binding '{name}' appears more than once in a match arm"),
                        arm.span,
                    ));
                }
            }

            if self.is_resolving() {
                let symbols = self.symbols_mut().expect("resolving");
                arm.environment = symbols.create_scope(Some(scope));
                arm.indexes.clear();
                for (name, field) in arm.bindings.iter().zip(&variant.fields) {
                    let binding = Expr::Let {
                        var_name: name.clone(),
                        index: (0, 0),
                        data_type: field.data_type.clone(),
                        value: Box::new(Expr::Unit),
                        mutable: false,
                        span: arm.span,
                    };
                    let slot = symbols.add_symbol(name, binding, arm.environment)?;
                    arm.indexes.push((arm.environment, slot));
                }
            }

            let arm_type = self.check(&mut arm.body, arm.environment)?;
            if let Some(first) = &result_type {
                self.compatible(
                    first,
                    &arm_type,
                    arm.environment,
                    result_span(&arm.body),
                    "match arms must have compatible types",
                )?;
            } else {
                result_type = Some(arm_type);
            }
        }

        let missing: Vec<&str> = def
            .variants
            .iter()
            .filter(|variant| !seen_variants.contains(&variant.name))
            .map(|variant| variant.name.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(CompileError::structure(
                &format!(
                    "non-exhaustive match on '{}'; missing {}",
                    def.name,
                    missing.join(", ")
                ),
                span,
            ));
        }
        Ok(result_type.expect("non-empty match"))
    }
}
