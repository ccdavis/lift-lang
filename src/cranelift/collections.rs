//! Lists and maps: literals, indexing, `len`, and the built-in methods of
//! strings, lists and maps.

use super::codegen::FnCtx;
use super::runtime::Rt;
use super::types::Operand;
use crate::semantic::CompileError;
use crate::syntax::{BuiltinMethod, DataType, Expr, KeyData, Span};
use cranelift::prelude::*;
use cranelift_module::Module;

impl<M: Module> FnCtx<'_, '_, M> {
    /// Store `operand` (a value of resolved type `ty`) into a collection or
    /// struct slot: the container takes ownership, so a borrowed heap value
    /// is retained first. Returns the `i64` the runtime stores.
    fn store_repr(
        &mut self,
        operand: &Operand,
        ty: &DataType,
        span: Span,
    ) -> Result<Value, CompileError> {
        let v = self.value_of(operand, span, "stored value")?;
        if operand.is_borrowed_heap() {
            self.emit_retain(v, ty);
        }
        Ok(self.pack_runtime_value(v, ty))
    }

    /// `[a, b, c]` — a new list of the recorded element type. Owned.
    pub(super) fn compile_list_literal(
        &mut self,
        element_type: &DataType,
        data: &[Expr],
        span: Span,
    ) -> Result<Operand, CompileError> {
        let elem_ty = self.resolve(element_type, span)?;
        let tag = self.type_tag(&elem_ty, span)?;
        let capacity = self.builder.ins().iconst(types::I64, data.len() as i64);
        let tag = self.builder.ins().iconst(types::I8, i64::from(tag));
        let list = self.call_rt_value(Rt::ListNew, &[capacity, tag], span)?;
        for (i, elem) in data.iter().enumerate() {
            let operand = self.compile_value(elem, "a list element")?;
            let v = self.store_repr(&operand, &elem_ty, elem.span())?;
            let i = self.builder.ins().iconst(types::I64, i as i64);
            self.call_rt(Rt::ListSet, &[list, i, v]);
        }
        Ok(Operand::owned(
            list,
            DataType::List {
                element_type: Box::new(elem_ty),
            },
        ))
    }

    /// `#{k: v, ...}` — a new map of the recorded key and value types.
    /// String keys are immortal literals (the map copies their content).
    /// Owned.
    pub(super) fn compile_map_literal(
        &mut self,
        key_type: &DataType,
        value_type: &DataType,
        data: &[(KeyData, Expr)],
        span: Span,
    ) -> Result<Operand, CompileError> {
        let key_ty = self.resolve(key_type, span)?;
        let value_ty = self.resolve(value_type, span)?;
        if !matches!(key_ty, DataType::Int | DataType::Bool | DataType::Str) {
            return self.fail(
                span,
                format!("map keys must be Int, Str or Bool, not {key_ty}"),
            );
        }
        let key_tag = self.type_tag(&key_ty, span)?;
        let value_tag = self.type_tag(&value_ty, span)?;
        let capacity = self.builder.ins().iconst(types::I64, data.len() as i64);
        let key_tag = self.builder.ins().iconst(types::I8, i64::from(key_tag));
        let value_tag = self.builder.ins().iconst(types::I8, i64::from(value_tag));
        let map = self.call_rt_value(Rt::MapNew, &[capacity, key_tag, value_tag], span)?;
        for (key, value) in data {
            let k = match key {
                KeyData::Int(i) => self.builder.ins().iconst(types::I64, *i),
                KeyData::Bool(b) => self.builder.ins().iconst(types::I64, i64::from(*b)),
                KeyData::Str(s) => self.string_literal(s, span)?,
            };
            let operand = self.compile_value(value, "a map value")?;
            let v = self.store_repr(&operand, &value_ty, value.span())?;
            self.call_rt(Rt::MapSet, &[map, k, v]);
        }
        Ok(Operand::owned(
            map,
            DataType::Map {
                key_type: Box::new(key_ty),
                value_type: Box::new(value_ty),
            },
        ))
    }

    /// `xs[i]` / `m[k]` — the element (retained by the runtime, so owned).
    /// An owned collection or key is released after the lookup.
    pub(super) fn compile_index(
        &mut self,
        expr: &Expr,
        index: &Expr,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let collection = self.compile_value(expr, "the indexed collection")?;
        let key = self.compile_value(index, "the index")?;
        let c = self.value_of(&collection, span, "collection")?;
        let k = self.value_of(&key, span, "index")?;
        let (getter, elem_ty) = match &collection.ty {
            DataType::List { element_type } => (Rt::ListGet, (**element_type).clone()),
            DataType::Map { value_type, .. } => (Rt::MapGet, (**value_type).clone()),
            other => {
                return self.fail(
                    expr.span(),
                    format!("cannot index into a value of type {other}"),
                )
            }
        };
        let raw = self.call_rt_value(getter, &[c, k], span)?;
        let v = self.unpack_runtime_value(raw, &elem_ty);
        self.release_owned(&collection)?;
        self.release_owned(&key)?;
        Ok(Operand::owned(v, elem_ty))
    }

    /// `len(x)` for a string (characters), list or map.
    pub(super) fn compile_len(&mut self, expr: &Expr, span: Span) -> Result<Operand, CompileError> {
        let operand = self.compile_value(expr, "the argument of len")?;
        let v = self.value_of(&operand, span, "argument of len")?;
        if matches!(operand.ty, DataType::Range) {
            let set = self.as_set(&operand, span)?;
            let sv = self.value_of(&set, span, "range set")?;
            let n = self.call_rt_value(Rt::SetLen, &[sv], span)?;
            self.release_owned(&set)?;
            self.release_owned(&operand)?;
            return Ok(Operand::owned(n, DataType::Int));
        }
        let len_fn = match &operand.ty {
            DataType::Str => Rt::StrLen,
            DataType::List { .. } => Rt::ListLen,
            DataType::Map { .. } => Rt::MapLen,
            DataType::Set { .. } => Rt::SetLen,
            other => return self.fail(expr.span(), format!("len() is not defined for {other}")),
        };
        let n = self.call_rt_value(len_fn, &[v], span)?;
        self.release_owned(&operand)?;
        Ok(Operand::owned(n, DataType::Int))
    }

    /// A built-in method: `receiver.method(args)`, with `args` already in
    /// parameter order. The runtime borrows its inputs; owned ones are
    /// released afterwards. Results that the runtime allocates or retains
    /// are owned.
    pub(super) fn compile_builtin(
        &mut self,
        builtin: &BuiltinMethod,
        receiver: Operand,
        args: Vec<Operand>,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let r = self.value_of(&receiver, span, "receiver")?;
        let arg = |i: usize, cg: &Self| -> Result<Value, CompileError> {
            match args.get(i) {
                Some(a) => cg.value_of(a, span, "argument"),
                None => cg.fail(
                    span,
                    format!("built-in {builtin:?} is missing argument {i}"),
                ),
            }
        };
        let element_type = |cg: &Self| -> Result<DataType, CompileError> {
            match &receiver.ty {
                DataType::List { element_type } => Ok((**element_type).clone()),
                other => cg.fail(
                    span,
                    format!("{builtin:?} needs a list receiver, got {other}"),
                ),
            }
        };
        let map_types = |cg: &Self| -> Result<(DataType, DataType), CompileError> {
            match &receiver.ty {
                DataType::Map {
                    key_type,
                    value_type,
                } => Ok(((**key_type).clone(), (**value_type).clone())),
                other => cg.fail(
                    span,
                    format!("{builtin:?} needs a map receiver, got {other}"),
                ),
            }
        };
        let list_of = |elem: DataType| DataType::List {
            element_type: Box::new(elem),
        };

        let result = match builtin {
            BuiltinMethod::StrUpper => self.owned_call(Rt::StrUpper, &[r], DataType::Str, span)?,
            BuiltinMethod::StrLower => self.owned_call(Rt::StrLower, &[r], DataType::Str, span)?,
            BuiltinMethod::StrTrim => self.owned_call(Rt::StrTrim, &[r], DataType::Str, span)?,
            BuiltinMethod::StrSubstring => {
                let (start, end) = (arg(0, self)?, arg(1, self)?);
                self.owned_call(Rt::StrSubstring, &[r, start, end], DataType::Str, span)?
            }
            BuiltinMethod::StrContains => {
                let needle = arg(0, self)?;
                self.bool_call(Rt::StrContains, &[r, needle], span)?
            }
            BuiltinMethod::StrStartsWith => {
                let prefix = arg(0, self)?;
                self.bool_call(Rt::StrStartsWith, &[r, prefix], span)?
            }
            BuiltinMethod::StrEndsWith => {
                let suffix = arg(0, self)?;
                self.bool_call(Rt::StrEndsWith, &[r, suffix], span)?
            }
            BuiltinMethod::StrIsEmpty => self.bool_call(Rt::StrIsEmpty, &[r], span)?,
            BuiltinMethod::StrSplit => {
                let delimiter = arg(0, self)?;
                self.owned_call(Rt::StrSplit, &[r, delimiter], list_of(DataType::Str), span)?
            }
            BuiltinMethod::StrReplace => {
                let (old, new) = (arg(0, self)?, arg(1, self)?);
                self.owned_call(Rt::StrReplace, &[r, old, new], DataType::Str, span)?
            }

            BuiltinMethod::ListFirst | BuiltinMethod::ListLast => {
                let elem = element_type(self)?;
                let getter = if matches!(builtin, BuiltinMethod::ListFirst) {
                    Rt::ListFirst
                } else {
                    Rt::ListLast
                };
                let raw = self.call_rt_value(getter, &[r], span)?;
                let v = self.unpack_runtime_value(raw, &elem);
                Operand::owned(v, elem)
            }
            BuiltinMethod::ListContains => {
                let elem = element_type(self)?;
                let item = arg(0, self)?;
                let item = self.pack_runtime_value(item, &elem);
                self.bool_call(Rt::ListContains, &[r, item], span)?
            }
            BuiltinMethod::ListAppend => {
                let item = arg(0, self)?;
                let item = self.pack_runtime_value(item, &element_type(self)?);
                self.owned_call(Rt::ListAppend, &[r, item], receiver.ty.clone(), span)?
            }
            BuiltinMethod::ListConcat => {
                let other = arg(0, self)?;
                self.owned_call(Rt::ListConcat, &[r, other], receiver.ty.clone(), span)?
            }
            BuiltinMethod::ListUpdated => {
                let index = arg(0, self)?;
                let item = arg(1, self)?;
                let item = self.pack_runtime_value(item, &element_type(self)?);
                self.owned_call(
                    Rt::ListUpdated,
                    &[r, index, item],
                    receiver.ty.clone(),
                    span,
                )?
            }
            BuiltinMethod::ListSlice => {
                let (start, end) = (arg(0, self)?, arg(1, self)?);
                self.owned_call(Rt::ListSlice, &[r, start, end], receiver.ty.clone(), span)?
            }
            BuiltinMethod::ListReverse => {
                self.owned_call(Rt::ListReverse, &[r], receiver.ty.clone(), span)?
            }
            BuiltinMethod::ListJoin => {
                let separator = arg(0, self)?;
                self.owned_call(Rt::ListJoin, &[r, separator], DataType::Str, span)?
            }
            BuiltinMethod::ListIsEmpty => self.bool_call(Rt::ListIsEmpty, &[r], span)?,

            BuiltinMethod::MapKeys => {
                let (k, _) = map_types(self)?;
                self.owned_call(Rt::MapKeys, &[r], list_of(k), span)?
            }
            BuiltinMethod::MapValues => {
                let (_, v) = map_types(self)?;
                self.owned_call(Rt::MapValues, &[r], list_of(v), span)?
            }
            BuiltinMethod::MapContainsKey => {
                let key = arg(0, self)?;
                self.bool_call(Rt::MapContainsKey, &[r, key], span)?
            }
            BuiltinMethod::MapWith => {
                let key = arg(0, self)?;
                let value = arg(1, self)?;
                let value = self.pack_runtime_value(value, &map_types(self)?.1);
                self.owned_call(Rt::MapWith, &[r, key, value], receiver.ty.clone(), span)?
            }
            BuiltinMethod::MapWithout => {
                let key = arg(0, self)?;
                self.owned_call(Rt::MapWithout, &[r, key], receiver.ty.clone(), span)?
            }
            BuiltinMethod::MapIsEmpty => self.bool_call(Rt::MapIsEmpty, &[r], span)?,
        };

        self.release_owned(&receiver)?;
        for a in &args {
            self.release_owned(a)?;
        }
        Ok(result)
    }

    /// A runtime call whose result is a fresh heap value of type `ty`.
    fn owned_call(
        &mut self,
        rt: Rt,
        args: &[Value],
        ty: DataType,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let v = self.call_rt_value(rt, args, span)?;
        Ok(Operand::owned(v, ty))
    }

    /// A runtime predicate call, widened to a Lift `Bool`.
    fn bool_call(&mut self, rt: Rt, args: &[Value], span: Span) -> Result<Operand, CompileError> {
        let v = self.call_rt_bool(rt, args, span)?;
        Ok(Operand::owned(v, DataType::Bool))
    }
}
