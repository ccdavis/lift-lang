//! Structs: literals, field reads and field assignment. Fields are
//! addressed by declaration index; the runtime keeps one interned
//! descriptor (name, field names, field type tags) per struct type, created
//! here while compiling and embedded in the code by address.

use super::codegen::FnCtx;
use super::runtime::Rt;
use super::types::{Operand, Ownership};
use crate::semantic::CompileError;
use crate::syntax::{DataType, EnumDef, Expr, MatchArm, Param, Span, StructDef, VariantDef};
use cranelift::prelude::*;
use cranelift_codegen::ir::BlockArg;
use cranelift_module::Module;

/// A struct field as the code generator sees it.
struct Field {
    index: usize,
    /// Resolved type.
    ty: DataType,
}

impl<M: Module> FnCtx<'_, '_, M> {
    /// The definition of the struct type named `type_name`.
    fn struct_def(&self, type_name: &str, span: Span) -> Result<StructDef, CompileError> {
        match self.resolve(&DataType::TypeRef(type_name.to_string()), span)? {
            DataType::Struct(def) => Ok(*def),
            other => self.fail(
                span,
                format!("{type_name} is not a struct type (it is {other})"),
            ),
        }
    }

    /// Field `name` of `def`: its declaration index and resolved type.
    fn field(&self, def: &StructDef, name: &str, span: Span) -> Result<Field, CompileError> {
        let (index, param) = def
            .fields
            .iter()
            .enumerate()
            .find(|(_, p)| p.name == name)
            .ok_or_else(|| {
                CompileError::codegen(&format!("struct {} has no field '{name}'", def.name), span)
            })?;
        Ok(Field {
            index,
            ty: self.resolve(&param.data_type, span)?,
        })
    }

    /// The address of the runtime descriptor of struct type `def`.
    fn struct_type_ptr(&mut self, def: &StructDef, span: Span) -> Result<Value, CompileError> {
        let mut fields: Vec<(&str, i8)> = Vec::with_capacity(def.fields.len());
        for p in &def.fields {
            let ty = self.resolve(&p.data_type, span)?;
            fields.push((p.name.as_str(), self.type_tag(&ty, span)?));
        }
        let ptr = crate::runtime::intern_struct_type(&def.name, &fields);
        Ok(self.builder.ins().iconst(self.ptr, ptr as i64))
    }

    fn descriptor_ptr(
        &mut self,
        name: &str,
        fields: &[Param],
        span: Span,
    ) -> Result<Value, CompileError> {
        let mut runtime_fields: Vec<(&str, i8)> = Vec::with_capacity(fields.len());
        for field in fields {
            let ty = self.resolve(&field.data_type, span)?;
            runtime_fields.push((field.name.as_str(), self.type_tag(&ty, span)?));
        }
        let ptr = crate::runtime::intern_struct_type(name, &runtime_fields);
        Ok(self.builder.ins().iconst(self.ptr, ptr as i64))
    }

    fn enum_def(&self, type_name: &str, span: Span) -> Result<EnumDef, CompileError> {
        match self.resolve(&DataType::TypeRef(type_name.to_string()), span)? {
            DataType::Enum(def) => Ok(*def),
            other => self.fail(
                span,
                format!("{type_name} is not an enum type (it is {other})"),
            ),
        }
    }

    fn enum_variant_ptr(
        &mut self,
        def: &EnumDef,
        variant: &VariantDef,
        span: Span,
    ) -> Result<Value, CompileError> {
        self.descriptor_ptr(
            &format!("{}.{}", def.name, variant.name),
            &variant.fields,
            span,
        )
    }

    pub(super) fn compile_enum_literal(
        &mut self,
        type_name: &str,
        variant_name: &str,
        fields: &[(String, Expr)],
        span: Span,
    ) -> Result<Operand, CompileError> {
        let def = self.enum_def(type_name, span)?;
        let variant = def
            .variants
            .iter()
            .find(|v| v.name == variant_name)
            .ok_or_else(|| {
                CompileError::codegen(
                    &format!("enum '{type_name}' has no variant '{variant_name}'"),
                    span,
                )
            })?;
        let ty_ptr = self.enum_variant_ptr(&def, variant, span)?;
        let value = self.call_rt_value(Rt::StructNew, &[ty_ptr], span)?;
        for (name, expr) in fields {
            let (index, declared) = variant
                .fields
                .iter()
                .enumerate()
                .find(|(_, p)| p.name == *name)
                .ok_or_else(|| {
                    CompileError::codegen(
                        &format!("variant '{type_name}.{variant_name}' has no field '{name}'"),
                        expr.span(),
                    )
                })?;
            let ty = self.resolve(&declared.data_type, expr.span())?;
            let operand = self.compile_value(expr, &format!("field '{name}'"))?;
            let field_value = self.value_of(&operand, expr.span(), name)?;
            if operand.is_borrowed_heap() {
                self.emit_retain(field_value, &ty);
            }
            let packed = self.pack_runtime_value(field_value, &ty);
            let index = self.builder.ins().iconst(types::I64, index as i64);
            self.call_rt(Rt::StructSetField, &[value, index, packed]);
        }
        Ok(Operand::owned(value, DataType::Enum(Box::new(def))))
    }

    pub(super) fn compile_match(
        &mut self,
        value: &Expr,
        arms: &[MatchArm],
        _span: Span,
    ) -> Result<Operand, CompileError> {
        let source = self.compile_value(value, "the match value")?;
        let source = self.make_owned(source)?;
        let enum_value = self.value_of(&source, value.span(), "match value")?;
        let DataType::Enum(def) = &source.ty else {
            return self.fail(value.span(), "match value is not an enum");
        };
        let def = (**def).clone();
        let arm_blocks: Vec<Block> = arms.iter().map(|_| self.builder.create_block()).collect();
        let merge = self.builder.create_block();

        for (i, arm) in arms.iter().enumerate() {
            if i + 1 == arms.len() {
                self.builder.ins().jump(arm_blocks[i], &[]);
                break;
            }
            let variant = def
                .variants
                .iter()
                .find(|v| v.name == arm.variant_name)
                .ok_or_else(|| CompileError::codegen("unknown enum match arm", arm.span))?;
            let descriptor = self.enum_variant_ptr(&def, variant, arm.span)?;
            let matches =
                self.call_rt_value(Rt::StructIsType, &[enum_value, descriptor], arm.span)?;
            let next = self.builder.create_block();
            self.builder
                .ins()
                .brif(matches, arm_blocks[i], &[], next, &[]);
            self.builder.switch_to_block(next);
            self.builder.seal_block(next);
        }

        let mut result_param = None;
        let mut result_type = DataType::Unit;
        for (i, arm) in arms.iter().enumerate() {
            self.builder.switch_to_block(arm_blocks[i]);
            self.builder.seal_block(arm_blocks[i]);
            let variant = def
                .variants
                .iter()
                .find(|v| v.name == arm.variant_name)
                .ok_or_else(|| CompileError::codegen("unknown enum match arm", arm.span))?;
            let old_scope = std::mem::replace(&mut self.scope, arm.environment);
            self.push_frame();
            for (field_index, (binding_index, field)) in
                arm.indexes.iter().zip(&variant.fields).enumerate()
            {
                let index = self.builder.ins().iconst(types::I64, field_index as i64);
                let raw = self.call_rt_value(Rt::StructGetField, &[enum_value, index], arm.span)?;
                let ty = self.resolve(&field.data_type, arm.span)?;
                let unpacked = self.unpack_runtime_value(raw, &ty);
                self.declare_var(*binding_index, ty, unpacked, false, arm.span)?;
            }
            let arm_value = self.compile(&arm.body)?;
            let arm_value = self.make_owned(arm_value)?;
            self.pop_frame()?;
            self.scope = old_scope;

            if i == 0 {
                result_type = arm_value.ty.clone();
                result_param = arm_value.value.map(|v| {
                    self.builder
                        .append_block_param(merge, self.builder.func.dfg.value_type(v))
                });
            }
            let args: Vec<BlockArg> = match (result_param, arm_value.value) {
                (Some(_), Some(v)) => vec![v.into()],
                (None, _) => {
                    self.release_owned(&arm_value)?;
                    Vec::new()
                }
                (Some(_), None) => {
                    return self.fail(arm.span, "match arm unexpectedly has no value")
                }
            };
            self.builder.ins().jump(merge, &args);
        }

        self.builder.switch_to_block(merge);
        self.builder.seal_block(merge);
        self.release_owned(&source)?;
        Ok(match result_param {
            Some(value) => Operand {
                value: Some(value),
                ty: result_type,
                ownership: Ownership::Owned,
            },
            None => Operand::unit(),
        })
    }

    /// `Point(x: 1, y: 2)` — a new struct; field values are evaluated in
    /// source order and stored by declaration index. Owned.
    pub(super) fn compile_struct_literal(
        &mut self,
        type_name: &str,
        fields: &[(String, Expr)],
        span: Span,
    ) -> Result<Operand, CompileError> {
        let def = self.struct_def(type_name, span)?;
        let ty_ptr = self.struct_type_ptr(&def, span)?;
        let s = self.call_rt_value(Rt::StructNew, &[ty_ptr], span)?;
        for (name, value) in fields {
            let field = self.field(&def, name, value.span())?;
            let operand = self.compile_value(value, &format!("field '{name}'"))?;
            let v = self.value_of(&operand, value.span(), name)?;
            if operand.is_borrowed_heap() {
                self.emit_retain(v, &field.ty);
            }
            let v = self.pack_runtime_value(v, &field.ty);
            let i = self.builder.ins().iconst(types::I64, field.index as i64);
            self.call_rt(Rt::StructSetField, &[s, i, v]);
        }
        Ok(Operand::owned(s, DataType::Struct(Box::new(def))))
    }

    /// `s.field` — the field's value (retained by the runtime, so owned).
    /// An owned struct operand is released after the read.
    pub(super) fn compile_field_access(
        &mut self,
        expr: &Expr,
        field_name: &str,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let target = self.compile_value(expr, "the struct")?;
        let s = self.value_of(&target, span, "struct")?;
        let DataType::Struct(def) = &target.ty else {
            return self.fail(
                expr.span(),
                format!(
                    "cannot access field '{field_name}' on a value of type {}",
                    target.ty
                ),
            );
        };
        let field = self.field(def, field_name, span)?;
        let i = self.builder.ins().iconst(types::I64, field.index as i64);
        let raw = self.call_rt_value(Rt::StructGetField, &[s, i], span)?;
        let v = self.unpack_runtime_value(raw, &field.ty);
        self.release_owned(&target)?;
        Ok(Operand::owned(v, field.ty))
    }

    /// `s.field := v` — the struct takes ownership of the new value; the
    /// runtime releases the old one. Has no value.
    pub(super) fn compile_field_assign(
        &mut self,
        expr: &Expr,
        field_name: &str,
        value: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let target = self.compile_value(expr, "the struct")?;
        let s = self.value_of(&target, span, "struct")?;
        let DataType::Struct(def) = &target.ty else {
            return self.fail(
                expr.span(),
                format!(
                    "cannot assign field '{field_name}' on a value of type {}",
                    target.ty
                ),
            );
        };
        let field = self.field(def, field_name, span)?;
        let operand =
            self.compile_value(value, &format!("the value assigned to '{field_name}'"))?;
        let v = self.value_of(&operand, value.span(), field_name)?;
        if operand.is_borrowed_heap() {
            self.emit_retain(v, &field.ty);
        }
        let v = self.pack_runtime_value(v, &field.ty);
        let i = self.builder.ins().iconst(types::I64, field.index as i64);
        self.call_rt(Rt::StructSetField, &[s, i, v]);
        self.release_owned(&target)?;
        Ok(Operand::unit())
    }
}
