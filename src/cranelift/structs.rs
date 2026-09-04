//! Structs: literals, field reads and field assignment. Fields are
//! addressed by declaration index; the runtime keeps one interned
//! descriptor (name, field names, field type tags) per struct type, created
//! here while compiling and embedded in the code by address.

use super::codegen::FnCtx;
use super::runtime::Rt;
use super::types::Operand;
use crate::semantic::CompileError;
use crate::syntax::{DataType, Expr, Span, StructDef};
use cranelift::prelude::*;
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
