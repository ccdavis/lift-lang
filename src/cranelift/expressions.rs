//! Literals, operators, `if`, `while`, `output` and range literals.

use super::codegen::FnCtx;
use super::runtime::Rt;
use super::types::{Operand, Ownership};
use crate::semantic::CompileError;
use crate::syntax::{DataType, Expr, LiteralData, Operator, Span};
use cranelift::prelude::*;
use cranelift_codegen::ir::BlockArg;
use cranelift_module::Module;

/// Message passed to the runtime when an integer is divided by zero.
static DIVISION_BY_ZERO: &[u8] = b"Division by zero\0";

impl<M: Module> FnCtx<'_, '_, M> {
    pub(super) fn compile_for(
        &mut self,
        source: &Expr,
        body: &Expr,
        index: (usize, usize),
        element_type: &DataType,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let source = self.compile_value(source, "for source")?;
        let value = self.value_of(&source, span, "for source")?;
        let tag = self.type_tag(&source.ty, span)?;
        let tag = self.builder.ins().iconst(types::I8, tag as i64);
        let iter = self.call_rt_value(Rt::IterNew, &[value, tag], span)?;
        self.release_owned(&source)?;
        let header = self.builder.create_block();
        let iteration = self.builder.create_block();
        let end = self.builder.create_block();
        self.builder.ins().jump(header, &[]);
        self.builder.switch_to_block(header);
        let more = self.call_rt_bool(Rt::IterNext, &[iter], span)?;
        self.builder.ins().brif(more, iteration, &[], end, &[]);
        self.builder.switch_to_block(iteration);
        self.builder.seal_block(iteration);
        self.push_frame();
        let raw = self.call_rt_value(Rt::IterValue, &[iter], span)?;
        let ty = self.resolve(element_type, span)?;
        let member = self.unpack_runtime_value(raw, &ty);
        self.declare_var(index, ty, member, false, span)?;
        let result = self.compile(body)?;
        self.release_owned(&result)?;
        self.pop_frame()?;
        self.builder.ins().jump(header, &[]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(end);
        self.builder.seal_block(end);
        self.call_rt(Rt::IterRelease, &[iter]);
        Ok(Operand::unit())
    }
    /// A literal. String literals are interned in the runtime's immortal
    /// pool while compiling and referenced by address, so no code runs to
    /// create them; they are borrowed (retain and release are no-ops).
    pub(super) fn compile_literal(
        &mut self,
        lit: &LiteralData,
        span: Span,
    ) -> Result<Operand, CompileError> {
        Ok(match lit {
            LiteralData::Int(i) => {
                let v = self.builder.ins().iconst(types::I64, *i);
                Operand::owned(v, DataType::Int)
            }
            LiteralData::Flt(f) => {
                let v = self.builder.ins().f64const(*f);
                Operand::owned(v, DataType::Flt)
            }
            LiteralData::Bool(b) => {
                let v = self.builder.ins().iconst(types::I64, i64::from(*b));
                Operand::owned(v, DataType::Bool)
            }
            LiteralData::Str(s) => {
                let v = self.string_literal(s, span)?;
                Operand::borrowed(v, DataType::Str)
            }
        })
    }

    /// The address of the immortal pooled string with content `s`.
    pub(super) fn string_literal(&mut self, s: &str, span: Span) -> Result<Value, CompileError> {
        let c = match std::ffi::CString::new(s) {
            Ok(c) => c,
            Err(_) => return self.fail(span, "string literal contains a NUL character"),
        };
        // SAFETY: `c` is NUL-terminated UTF-8; the pool outlives the
        // compiled program (it is cleaned up after execution).
        let ptr = unsafe { crate::runtime::lift_str_literal(c.as_ptr()) };
        Ok(self.builder.ins().iconst(self.ptr, ptr as i64))
    }

    /// A binary operator. `and`/`or` short-circuit; everything else
    /// evaluates both operands (left first) and dispatches on their types:
    /// strings, floats (an `Int` operand is converted), structural equality
    /// on heap types, integers otherwise. Owned operands are released once
    /// the result has been computed.
    pub(super) fn compile_binary(
        &mut self,
        left: &Expr,
        op: &Operator,
        right: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        if matches!(op, Operator::And | Operator::Or) {
            return self.compile_short_circuit(left, op, right, span);
        }

        let lhs = self.compile_value(left, "the left operand")?;
        let rhs = self.compile_value(right, "the right operand")?;
        let l = self.value_of(&lhs, span, "left operand")?;
        let r = self.value_of(&rhs, span, "right operand")?;

        let structural_eq = Self::structural_eq_fn(&lhs.ty);
        let result = if matches!(
            op,
            Operator::Union | Operator::Intersection | Operator::Difference | Operator::Subset
        ) {
            let a = self.as_set(&lhs, span)?;
            let b = self.as_set(&rhs, span)?;
            let av = self.value_of(&a, span, "set")?;
            let bv = self.value_of(&b, span, "set")?;
            let out = if matches!(op, Operator::Subset) {
                Operand::owned(
                    self.call_rt_bool(Rt::SetSubset, &[av, bv], span)?,
                    DataType::Bool,
                )
            } else {
                let code = self.builder.ins().iconst(
                    types::I8,
                    match op {
                        Operator::Union => 0,
                        Operator::Intersection => 1,
                        _ => 2,
                    },
                );
                Operand::owned(
                    self.call_rt_value(Rt::SetAlgebra, &[av, bv, code], span)?,
                    a.ty.clone(),
                )
            };
            self.release_owned(&a)?;
            self.release_owned(&b)?;
            out
        } else if matches!(op, Operator::In | Operator::NotIn) {
            let found = match &rhs.ty {
                DataType::List { .. } => {
                    let member = self.pack_runtime_value(l, &lhs.ty);
                    self.call_rt_bool(Rt::ListContains, &[r, member], span)?
                }
                DataType::Map { .. } => self.call_rt_bool(Rt::MapContainsKey, &[r, l], span)?,
                _ => {
                    let set = self.as_set(&rhs, span)?;
                    let sv = self.value_of(&set, span, "set")?;
                    let found = self.call_rt_bool(Rt::SetContains, &[sv, l], span)?;
                    self.release_owned(&set)?;
                    found
                }
            };
            Operand::owned(
                self.bool_or_negation(found, matches!(op, Operator::NotIn)),
                DataType::Bool,
            )
        } else if matches!(op, Operator::Eq | Operator::Neq)
            && matches!(
                (&lhs.ty, &rhs.ty),
                (DataType::Range, DataType::Set { .. }) | (DataType::Set { .. }, DataType::Range)
            )
        {
            let a = self.as_set(&lhs, span)?;
            let b = self.as_set(&rhs, span)?;
            let av = self.value_of(&a, span, "set")?;
            let bv = self.value_of(&b, span, "set")?;
            let eq = self.call_rt_bool(Rt::SetEq, &[av, bv], span)?;
            let result = Operand::owned(
                self.bool_or_negation(eq, matches!(op, Operator::Neq)),
                DataType::Bool,
            );
            self.release_owned(&a)?;
            self.release_owned(&b)?;
            result
        } else if matches!(op, Operator::Range) {
            let range = self.call_rt_value(Rt::RangeNew, &[l, r], span)?;
            Operand::owned(range, DataType::Range)
        } else if let Some(eq_fn) =
            structural_eq.filter(|_| matches!(op, Operator::Eq | Operator::Neq))
        {
            let eq = self.call_rt_bool(eq_fn, &[l, r], span)?;
            let v = self.bool_or_negation(eq, matches!(op, Operator::Neq));
            Operand::owned(v, DataType::Bool)
        } else if matches!(op, Operator::Eq | Operator::Neq)
            && matches!(lhs.ty, DataType::Fn { .. })
        {
            // Closures compare by identity.
            let cc = if matches!(op, Operator::Eq) {
                IntCC::Equal
            } else {
                IntCC::NotEqual
            };
            let cmp = self.builder.ins().icmp(cc, l, r);
            let v = self.builder.ins().uextend(types::I64, cmp);
            Operand::owned(v, DataType::Bool)
        } else if matches!(op, Operator::Add)
            && matches!((&lhs.ty, &rhs.ty), (DataType::Str, DataType::Str))
        {
            let s = self.call_rt_value(Rt::StrConcat, &[l, r], span)?;
            Operand::owned(s, DataType::Str)
        } else if matches!(lhs.ty, DataType::Flt) || matches!(rhs.ty, DataType::Flt) {
            let l = self.promote_to_float(l, &lhs.ty);
            let r = self.promote_to_float(r, &rhs.ty);
            self.float_op(op, l, r, span)?
        } else if matches!(lhs.ty, DataType::Int | DataType::Bool)
            && matches!(rhs.ty, DataType::Int | DataType::Bool)
        {
            self.int_op(op, l, r, span)?
        } else {
            return self.fail(
                span,
                format!(
                    "operator `{op:?}` is not defined for {} and {}",
                    lhs.ty, rhs.ty
                ),
            );
        };
        self.release_owned(&lhs)?;
        self.release_owned(&rhs)?;
        Ok(result)
    }

    /// The runtime equality function of a heap type compared structurally.
    fn structural_eq_fn(ty: &DataType) -> Option<Rt> {
        Some(match ty {
            DataType::Str => Rt::StrEq,
            DataType::List { .. } => Rt::ListEq,
            DataType::Map { .. } => Rt::MapEq,
            DataType::Range => Rt::RangeEq,
            DataType::Set { .. } => Rt::SetEq,
            DataType::Struct(_) | DataType::Enum(_) => Rt::StructEq,
            _ => return None,
        })
    }

    /// `v` (a `Bool` as 0/1), negated when `negate`.
    fn bool_or_negation(&mut self, v: Value, negate: bool) -> Value {
        if negate {
            let one = self.builder.ins().iconst(types::I64, 1);
            self.builder.ins().bxor(v, one)
        } else {
            v
        }
    }

    /// An `Int` operand of a mixed arithmetic or comparison converted to
    /// `Flt`; a `Flt` operand unchanged.
    fn promote_to_float(&mut self, v: Value, ty: &DataType) -> Value {
        if matches!(ty, DataType::Flt) {
            v
        } else {
            self.builder.ins().fcvt_from_sint(types::F64, v)
        }
    }

    fn float_op(
        &mut self,
        op: &Operator,
        l: Value,
        r: Value,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let cmp = |cc: FloatCC, cg: &mut Self| {
            let c = cg.builder.ins().fcmp(cc, l, r);
            let v = cg.builder.ins().uextend(types::I64, c);
            Operand::owned(v, DataType::Bool)
        };
        Ok(match op {
            Operator::Add => Operand::owned(self.builder.ins().fadd(l, r), DataType::Flt),
            Operator::Sub => Operand::owned(self.builder.ins().fsub(l, r), DataType::Flt),
            Operator::Mul => Operand::owned(self.builder.ins().fmul(l, r), DataType::Flt),
            Operator::Div => Operand::owned(self.builder.ins().fdiv(l, r), DataType::Flt),
            Operator::Gt => cmp(FloatCC::GreaterThan, self),
            Operator::Lt => cmp(FloatCC::LessThan, self),
            Operator::Gte => cmp(FloatCC::GreaterThanOrEqual, self),
            Operator::Lte => cmp(FloatCC::LessThanOrEqual, self),
            Operator::Eq => cmp(FloatCC::Equal, self),
            Operator::Neq => cmp(FloatCC::NotEqual, self),
            _ => return self.fail(span, format!("operator `{op:?}` is not defined for Flt")),
        })
    }

    /// Integer arithmetic wraps; division by zero is a runtime error and
    /// `i64::MIN / -1` wraps to `i64::MIN` instead of trapping.
    fn int_op(
        &mut self,
        op: &Operator,
        l: Value,
        r: Value,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let cmp = |cc: IntCC, cg: &mut Self| {
            let c = cg.builder.ins().icmp(cc, l, r);
            let v = cg.builder.ins().uextend(types::I64, c);
            Operand::owned(v, DataType::Bool)
        };
        Ok(match op {
            Operator::Add => Operand::owned(self.builder.ins().iadd(l, r), DataType::Int),
            Operator::Sub => Operand::owned(self.builder.ins().isub(l, r), DataType::Int),
            Operator::Mul => Operand::owned(self.builder.ins().imul(l, r), DataType::Int),
            Operator::Div => Operand::owned(self.checked_div(l, r), DataType::Int),
            Operator::Gt => cmp(IntCC::SignedGreaterThan, self),
            Operator::Lt => cmp(IntCC::SignedLessThan, self),
            Operator::Gte => cmp(IntCC::SignedGreaterThanOrEqual, self),
            Operator::Lte => cmp(IntCC::SignedLessThanOrEqual, self),
            Operator::Eq => cmp(IntCC::Equal, self),
            Operator::Neq => cmp(IntCC::NotEqual, self),
            _ => return self.fail(span, format!("operator `{op:?}` is not defined for Int")),
        })
    }

    /// `l / r` for integers: a zero divisor reports "Division by zero"
    /// through the runtime (which exits), and a divisor of -1 is computed as
    /// a wrapping negation so that `i64::MIN / -1` cannot trap.
    fn checked_div(&mut self, l: Value, r: Value) -> Value {
        let error_block = self.builder.create_block();
        let divide_block = self.builder.create_block();
        let negate_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        let result = self.builder.append_block_param(merge_block, types::I64);

        let is_zero = self.builder.ins().icmp_imm(IntCC::Equal, r, 0);
        self.builder
            .ins()
            .brif(is_zero, error_block, &[], divide_block, &[]);

        self.builder.switch_to_block(error_block);
        self.builder.seal_block(error_block);
        let msg = self
            .builder
            .ins()
            .iconst(self.ptr, DIVISION_BY_ZERO.as_ptr() as i64);
        self.call_rt(Rt::RuntimeError, &[msg]);
        // The runtime never returns; the trap only ends the block.
        self.builder.ins().trap(TrapCode::unwrap_user(1));

        self.builder.switch_to_block(divide_block);
        self.builder.seal_block(divide_block);
        let is_minus_one = self.builder.ins().icmp_imm(IntCC::Equal, r, -1);
        let quotient_block = self.builder.create_block();
        self.builder
            .ins()
            .brif(is_minus_one, negate_block, &[], quotient_block, &[]);

        self.builder.switch_to_block(negate_block);
        self.builder.seal_block(negate_block);
        let negated = self.builder.ins().ineg(l);
        self.builder.ins().jump(merge_block, &[negated.into()]);

        self.builder.switch_to_block(quotient_block);
        self.builder.seal_block(quotient_block);
        let quotient = self.builder.ins().sdiv(l, r);
        self.builder.ins().jump(merge_block, &[quotient.into()]);

        self.builder.switch_to_block(merge_block);
        self.builder.seal_block(merge_block);
        result
    }

    /// `a and b` / `a or b`: `b` is evaluated only when `a` does not decide
    /// the result.
    fn compile_short_circuit(
        &mut self,
        left: &Expr,
        op: &Operator,
        right: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let lhs = self.compile_value(left, "the left operand")?;
        let l = self.value_of(&lhs, span, "left operand")?;
        let rhs_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        let result = self.builder.append_block_param(merge_block, types::I64);

        // `and`: a false left operand is the result; `or`: a true one is.
        if matches!(op, Operator::And) {
            self.builder
                .ins()
                .brif(l, rhs_block, &[], merge_block, &[l.into()]);
        } else {
            self.builder
                .ins()
                .brif(l, merge_block, &[l.into()], rhs_block, &[]);
        }

        self.builder.switch_to_block(rhs_block);
        self.builder.seal_block(rhs_block);
        let rhs = self.compile_value(right, "the right operand")?;
        let r = self.value_of(&rhs, span, "right operand")?;
        self.builder.ins().jump(merge_block, &[r.into()]);

        self.builder.switch_to_block(merge_block);
        self.builder.seal_block(merge_block);
        Ok(Operand::owned(result, DataType::Bool))
    }

    /// `not b` and `-n`.
    pub(super) fn compile_unary(
        &mut self,
        op: &Operator,
        expr: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let operand = self.compile_value(expr, "the operand")?;
        let v = self.value_of(&operand, span, "operand")?;
        let result = match (op, &operand.ty) {
            (Operator::ToSet, _) => {
                let set = self.as_set(&operand, span)?;
                self.make_owned(set)?
            }
            (Operator::Not, _) => {
                let c = self.builder.ins().icmp_imm(IntCC::Equal, v, 0);
                let r = self.builder.ins().uextend(types::I64, c);
                Operand::owned(r, DataType::Bool)
            }
            (Operator::Sub, DataType::Flt) => {
                Operand::owned(self.builder.ins().fneg(v), DataType::Flt)
            }
            (Operator::Sub, DataType::Int) => {
                Operand::owned(self.builder.ins().ineg(v), DataType::Int)
            }
            _ => {
                return self.fail(
                    span,
                    format!("unary operator `{op:?}` is not defined for {}", operand.ty),
                )
            }
        };
        self.release_owned(&operand)?;
        Ok(result)
    }

    /// `if c { a } else { b }` — each arm runs in its own scope and its
    /// value is made owned, so the merged value is owned whichever arm ran.
    /// An `if` whose arms have no value has none either.
    pub(super) fn compile_if(
        &mut self,
        cond: &Expr,
        then: &Expr,
        final_else: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let c = self.compile_value(cond, "the condition")?;
        let c = self.value_of(&c, span, "condition")?;
        let then_block = self.builder.create_block();
        let else_block = self.builder.create_block();
        let merge_block = self.builder.create_block();
        self.builder.ins().brif(c, then_block, &[], else_block, &[]);

        self.builder.switch_to_block(then_block);
        self.builder.seal_block(then_block);
        let then_value = self.compile_arm(then)?;
        let result = then_value.value.map(|v| {
            let ty = self.builder.func.dfg.value_type(v);
            self.builder.append_block_param(merge_block, ty)
        });
        let args: Vec<BlockArg> = then_value.value.into_iter().map(Into::into).collect();
        self.builder.ins().jump(merge_block, &args);

        self.builder.switch_to_block(else_block);
        self.builder.seal_block(else_block);
        let else_value = self.compile_arm(final_else)?;
        let args: Vec<BlockArg> = match (result, else_value.value) {
            (Some(_), Some(v)) => vec![v.into()],
            (Some(_), None) => {
                return self.fail(
                    span,
                    "the `else` branch has no value but the `if` needs one",
                )
            }
            (None, _) => {
                // The `if` has no value; a value from the else arm is discarded.
                self.release_owned(&else_value)?;
                Vec::new()
            }
        };
        self.builder.ins().jump(merge_block, &args);

        self.builder.switch_to_block(merge_block);
        self.builder.seal_block(merge_block);
        Ok(match result {
            Some(v) => Operand {
                value: Some(v),
                ty: then_value.ty,
                ownership: Ownership::Owned,
            },
            None => Operand::unit(),
        })
    }

    /// One arm of an `if`: its own scope, its value made owned.
    fn compile_arm(&mut self, arm: &Expr) -> Result<Operand, CompileError> {
        self.push_frame();
        let value = self.compile(arm)?;
        let value = self.make_owned(value)?;
        self.pop_frame()?;
        Ok(value)
    }

    /// `while c { body }` — the body runs in its own scope each iteration
    /// and its value is discarded. Has no value.
    pub(super) fn compile_while(
        &mut self,
        cond: &Expr,
        body: &Expr,
    ) -> Result<Operand, CompileError> {
        let header = self.builder.create_block();
        let body_block = self.builder.create_block();
        let exit = self.builder.create_block();
        self.builder.ins().jump(header, &[]);

        self.builder.switch_to_block(header);
        let c = self.compile_value(cond, "the loop condition")?;
        let c = self.value_of(&c, cond.span(), "condition")?;
        self.builder.ins().brif(c, body_block, &[], exit, &[]);

        self.builder.switch_to_block(body_block);
        self.builder.seal_block(body_block);
        self.push_frame();
        let value = self.compile(body)?;
        self.release_owned(&value)?;
        self.pop_frame()?;
        self.builder.ins().jump(header, &[]);
        // Both predecessors of the header (the entry jump and the back edge)
        // exist now.
        self.builder.seal_block(header);

        self.builder.switch_to_block(exit);
        self.builder.seal_block(exit);
        Ok(Operand::unit())
    }

    /// `output(a, b, ...)` — the values separated by single spaces, then a
    /// newline. Has no value.
    pub(super) fn compile_output(&mut self, data: &[Expr]) -> Result<Operand, CompileError> {
        for expr in data {
            let operand = self.compile_value(expr, "an output argument")?;
            self.output_operand(&operand, expr.span())?;
            self.release_owned(&operand)?;
        }
        self.call_rt(Rt::OutputNewline, &[]);
        Ok(Operand::unit())
    }

    /// Print one value through the runtime formatter for its type. The
    /// runtime separates values on a line by itself. A function value has no
    /// runtime formatter, so its text (`<fn(Int): Int>`, as the interpreter
    /// prints it) is fixed here at compile time.
    pub(super) fn output_operand(
        &mut self,
        operand: &Operand,
        span: Span,
    ) -> Result<(), CompileError> {
        let v = self.value_of(operand, span, "output argument")?;
        match &operand.ty {
            DataType::Int => self.call_rt(Rt::OutputInt, &[v]),
            DataType::Flt => self.call_rt(Rt::OutputFloat, &[v]),
            DataType::Bool => {
                let b = self.builder.ins().ireduce(types::I8, v);
                self.call_rt(Rt::OutputBool, &[b])
            }
            DataType::Str => self.call_rt(Rt::OutputStr, &[v]),
            DataType::Range => self.call_rt(Rt::OutputRange, &[v]),
            DataType::Set { .. } => self.call_rt(Rt::OutputSet, &[v]),
            DataType::List { .. } => self.call_rt(Rt::OutputList, &[v]),
            DataType::Map { .. } => self.call_rt(Rt::OutputMap, &[v]),
            DataType::Struct(_) | DataType::Enum(_) => self.call_rt(Rt::OutputStruct, &[v]),
            DataType::Fn {
                params,
                return_type,
            } => {
                let params: Vec<String> = params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, p.data_type))
                    .collect();
                let text = format!("<fn({}): {return_type}>", params.join(", "));
                let ptr = self.string_literal(&text, span)?;
                self.call_rt(Rt::OutputText, &[ptr])
            }
            other => {
                return self.fail(span, format!("cannot output a value of type {other}"));
            }
        };
        Ok(())
    }

    pub(super) fn as_set(
        &mut self,
        operand: &Operand,
        span: Span,
    ) -> Result<Operand, CompileError> {
        if matches!(operand.ty, DataType::Set { .. }) {
            return Ok(Operand::borrowed(
                self.value_of(operand, span, "set")?,
                operand.ty.clone(),
            ));
        }
        let element_type = match &operand.ty {
            DataType::Set { element_type } | DataType::List { element_type } => {
                element_type.clone()
            }
            DataType::Range => Box::new(DataType::Int),
            _ => return self.fail(span, "expected set, range or list"),
        };
        let value = self.value_of(operand, span, "set source")?;
        let tag = self.type_tag(&operand.ty, span)?;
        let tag = self.builder.ins().iconst(types::I8, tag as i64);
        let set = self.call_rt_value(Rt::SetFrom, &[value, tag], span)?;
        Ok(Operand::owned(set, DataType::Set { element_type }))
    }
}
