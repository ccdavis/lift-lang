//! Variables: `let`, variable reads, assignment, and the bodies of blocks
//! and the program (which own the variables they declare).

use super::codegen::FnCtx;
use super::types::Operand;
use crate::compile_types::is_heap_type;
use crate::semantic::CompileError;
use crate::syntax::{DataType, Expr, Span};
use cranelift::prelude::*;
use cranelift_module::Module;

impl<M: Module> FnCtx<'_, '_, M> {
    /// `let x = v` — evaluate `v`, take ownership of it (retaining a
    /// borrowed heap value) and give symbol `index` a slot of the recorded
    /// type. Has no value.
    pub(super) fn compile_let(
        &mut self,
        index: (usize, usize),
        name: &str,
        data_type: &DataType,
        value: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let operand = self.compile_value(value, &format!("the value of '{name}'"))?;
        let operand = self.make_owned(operand)?;
        let ty = self.resolve(data_type, span)?;
        let v = self.value_of(&operand, span, name)?;
        self.declare_var(index, ty, v, false, span)?;
        Ok(Operand::unit())
    }

    /// A variable read: borrowed from its slot. A name that denotes a
    /// function is a function value: a closure over it is materialised.
    pub(super) fn compile_variable(
        &mut self,
        index: (usize, usize),
        name: &str,
        span: Span,
    ) -> Result<Operand, CompileError> {
        if self.symbols.is_function(&index) {
            let env = self.function_env(index, name, span)?;
            return self.materialize_closure(env, span);
        }
        self.load_var(index, name, span)
    }

    /// `x := v` — the slot takes ownership of the new value and releases the
    /// old one (new first, so `x := x` never frees the value being stored).
    /// Has no value.
    pub(super) fn compile_assign(
        &mut self,
        index: (usize, usize),
        name: &str,
        value: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let operand = self.compile_value(value, &format!("the value assigned to '{name}'"))?;
        let operand = self.make_owned(operand)?;
        let new = self.value_of(&operand, span, name)?;
        let var = self.var(index, name, span)?;
        if is_heap_type(&var.ty) {
            let old = self.builder.ins().stack_load(var.cl_ty, var.slot, 0);
            self.emit_release(old, &var.ty);
        }
        self.builder.ins().stack_store(new, var.slot, 0);
        Ok(Operand::unit())
    }

    /// The statements of a block or of the program, run in scope `env`.
    /// Every statement's value but the last is discarded (an owned heap
    /// value is released); the last one is the body's value, made owned
    /// before the body's own variables are released.
    pub(super) fn compile_body(
        &mut self,
        body: &[Expr],
        env: usize,
    ) -> Result<Operand, CompileError> {
        let outer_scope = std::mem::replace(&mut self.scope, env);
        self.push_frame();
        let mut result = Operand::unit();
        for (i, stmt) in body.iter().enumerate() {
            let operand = self.compile(stmt)?;
            if i + 1 == body.len() {
                result = operand;
            } else {
                self.release_owned(&operand)?;
            }
        }
        let result = self.make_owned(result)?;
        self.pop_frame()?;
        self.scope = outer_scope;
        Ok(result)
    }
}
