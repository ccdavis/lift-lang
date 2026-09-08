//! Core of the Cranelift backend: the per-program driver ([`CodeGenerator`]),
//! the per-function context ([`FnCtx`]) that every `compile_*` method runs
//! in, and the expression dispatcher ([`FnCtx::compile`]).
//!
//! # Ownership invariant
//!
//! Every heap value (`Str`, `List`, `Map`, `Range`, a struct, an `Fn`
//! closure) is reference counted by the runtime. Compiling an expression
//! yields an [`Operand`] that records, besides the value and its resolved
//! type, whether the value is **owned** — the holder has a +1 reference it
//! must release or hand over — or **borrowed** — the reference belongs to a
//! variable, parameter or capture slot that outlives the use. The rules:
//!
//! * Every result of a user-function call, an indirect call, a runtime
//!   `_new`/method function, an index or field read (the runtime retains
//!   what it hands out) and a closure materialisation is owned. A variable
//!   read is borrowed; a string literal is immortal and borrowed.
//! * The consumer acts on the ownership: a `let`, an assignment, a
//!   collection or struct store and a closure capture retain a borrowed
//!   value and take an owned one as it is; `output`, operators, built-in
//!   methods, `len`, indexing and discarded statement values (including the
//!   tail of a `while` body) release an owned value once they are done.
//! * Call arguments are evaluated in source order and bound by parameter
//!   name; they are passed borrowed. A callee never releases a parameter or
//!   a capture; the caller releases an owned argument after the call. A
//!   `cpy` heap parameter is retained at entry and released at exit, since
//!   the body may reassign it.
//! * A block yields an owned value: a borrowed tail is retained before the
//!   block's own variables are released, so returning a local, a parameter
//!   or a capture is always safe. So does an `if` (each arm is made owned),
//!   and therefore a function body: a function always returns an owned
//!   reference and releases all of its locals unconditionally.
//! * Variable slots are keyed by symbol index `(scope, slot)`. A block
//!   releases the heap variables it declared when it ends, on every path out
//!   of it; that also covers a `let` inside a loop body, which is released
//!   at the end of every iteration.

use super::runtime::{declare_runtime_functions, Rt};
use super::types::{
    data_type_to_cranelift_type, data_type_to_type_tag, Operand, Ownership, VarInfo,
};
use crate::compile_types::is_heap_type;
use crate::semantic::{resolve_type, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, Span};
use cranelift::prelude::*;
use cranelift_codegen::ir::FuncRef;
use cranelift_module::{FuncId, Linkage, Module};
use std::collections::HashMap;

/// A parameter of a compiled function.
#[derive(Clone, Debug)]
pub(super) struct FnParam {
    pub name: String,
    pub index: (usize, usize),
    /// Resolved type.
    pub ty: DataType,
    /// Declared `cpy`: the body may reassign it.
    pub copy: bool,
}

/// A variable a function reads from an enclosing scope. It is passed as a
/// hidden trailing parameter on direct calls and stored in the closure
/// record when the function is used as a value.
#[derive(Clone, Debug)]
pub(super) struct Capture {
    pub index: (usize, usize),
    /// Resolved type.
    pub ty: DataType,
}

/// What the module knows about one function (named or anonymous), keyed by
/// the scope id of its lambda (`Expr::Lambda::environment`), which is unique
/// per function.
#[derive(Clone, Debug)]
pub(super) struct FnInfo {
    pub env: usize,
    /// The source name, for messages.
    pub display_name: String,
    /// The body: `(params..., captures...) -> ret`.
    pub func_id: FuncId,
    /// The thunk used for indirect calls: `(closure, params...) -> ret`. It
    /// loads the captures from the closure record and calls the body.
    pub thunk_id: FuncId,
    /// The body's signature.
    pub sig: Signature,
    pub params: Vec<FnParam>,
    pub captures: Vec<Capture>,
    /// Resolved return type; `Unit` for a function without a value.
    pub ret: DataType,
}

impl FnInfo {
    /// The `Fn(...)` type of a closure over this function.
    pub fn fn_type(&self) -> DataType {
        DataType::Fn {
            params: self
                .params
                .iter()
                .map(|p| crate::syntax::FnTypeParam {
                    name: p.name.clone(),
                    data_type: p.ty.clone(),
                    span: crate::syntax::Span::NONE,
                })
                .collect(),
            return_type: Box::new(self.ret.clone()),
        }
    }
}

/// Everything the per-function contexts share: the declared runtime
/// functions and the table of user functions.
pub(super) struct ProgramInfo {
    /// `FuncId` of each runtime function, indexed by `Rt as usize`.
    pub runtime: Vec<FuncId>,
    /// User functions by lambda environment scope.
    pub functions: HashMap<usize, FnInfo>,
}

/// Compiles one program into a Cranelift module.
pub struct CodeGenerator<'a, M: Module> {
    pub(super) module: &'a mut M,
    pub(super) builder_context: FunctionBuilderContext,
    pub(super) program: ProgramInfo,
}

impl<'a, M: Module> CodeGenerator<'a, M> {
    /// Create a code generator, declaring the runtime functions in `module`.
    pub fn new(module: &'a mut M) -> Result<Self, CompileError> {
        let runtime = declare_runtime_functions(module)?;
        Ok(Self {
            module,
            builder_context: FunctionBuilderContext::new(),
            program: ProgramInfo {
                runtime,
                functions: HashMap::new(),
            },
        })
    }

    /// Compile a whole program: every function it defines (named and
    /// anonymous, at any nesting depth), then a `main` that runs the
    /// program body and returns its value as an `i64`.
    ///
    /// `main` returns an `Int`/`Bool` result as is and the bits of a `Flt`
    /// result; a heap or `Unit` result yields 0 (an owned heap result is
    /// released before returning).
    pub fn compile_program(
        &mut self,
        expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<FuncId, CompileError> {
        self.compile_functions(expr, symbols)?;

        let mut sig = self.module.make_signature();
        sig.returns.push(AbiParam::new(types::I64));
        let main_id = self
            .module
            .declare_function("main", Linkage::Export, &sig)
            .map_err(|e| CompileError::codegen(&format!("cannot declare main: {e}"), Span::NONE))?;

        self.build_function(symbols, sig, "main", main_id, |cg| {
            let entry = cg.builder.create_block();
            cg.builder.switch_to_block(entry);
            cg.builder.seal_block(entry);

            let result = cg.compile(expr)?;
            let value = match result.value {
                None => cg.builder.ins().iconst(types::I64, 0),
                // The CLI prints a primitive final value from the return
                // register; a heap value is printed here, the way the
                // interpreter prints its final value, and then released.
                Some(_) if is_heap_type(&result.ty) => {
                    cg.output_operand(&result, expr.span())?;
                    cg.call_rt(Rt::OutputNewline, &[]);
                    cg.release_owned(&result)?;
                    cg.builder.ins().iconst(types::I64, 0)
                }
                Some(v) if matches!(result.ty, DataType::Flt) => {
                    cg.builder.ins().bitcast(types::I64, MemFlags::new(), v)
                }
                Some(v) => v,
            };
            cg.builder.ins().return_(&[value]);
            Ok(())
        })?;
        Ok(main_id)
    }

    /// Build the body of the function `func_id` (already declared with
    /// `sig`): run `body` in a fresh [`FnCtx`], then define the function in
    /// the module. With `LIFT_DEBUG_IR` set the IR is printed to stderr.
    pub(super) fn build_function(
        &mut self,
        symbols: &SymbolTable,
        sig: Signature,
        name: &str,
        func_id: FuncId,
        body: impl FnOnce(&mut FnCtx<'_, '_, M>) -> Result<(), CompileError>,
    ) -> Result<(), CompileError> {
        let mut ctx = self.module.make_context();
        ctx.func.signature = sig;
        {
            let builder = FunctionBuilder::new(&mut ctx.func, &mut self.builder_context);
            let mut cg = FnCtx::new(&mut *self.module, builder, symbols, &self.program);
            body(&mut cg)?;
            cg.builder.finalize();
        }
        let debug_ir = std::env::var_os("LIFT_DEBUG_IR").is_some();
        if debug_ir {
            eprintln!("=== Cranelift IR for {name} ===\n{}", ctx.func.display());
        }
        self.module
            .define_function(func_id, &mut ctx)
            .map_err(|e| {
                let ir = if debug_ir {
                    format!("\n{}", ctx.func.display())
                } else {
                    String::new()
                };
                CompileError::codegen(
                    &format!("cannot define function {name}: {e}{ir}"),
                    Span::NONE,
                )
            })?;
        self.module.clear_context(&mut ctx);
        Ok(())
    }
}

/// The context every `compile_*` method runs in: the function being built,
/// the symbol table, the runtime and user functions imported so far, and
/// the variables in scope.
pub(super) struct FnCtx<'a, 'b, M: Module> {
    pub(super) module: &'a mut M,
    pub(super) builder: FunctionBuilder<'b>,
    pub(super) symbols: &'a SymbolTable,
    pub(super) program: &'a ProgramInfo,
    /// The target's pointer type.
    pub(super) ptr: Type,
    /// Variable slots in scope, by symbol index.
    pub(super) vars: HashMap<(usize, usize), VarInfo>,
    /// The symbol-table scope of the code being compiled; type names are
    /// resolved from here.
    pub(super) scope: usize,
    /// One entry per open scope: the variables it declared, in order.
    frames: Vec<Vec<(usize, usize)>>,
    /// Runtime functions imported into this function, by `Rt as usize`.
    rt_refs: Vec<Option<FuncRef>>,
    /// User function bodies imported into this function, by environment.
    fn_refs: HashMap<usize, FuncRef>,
    /// User function thunks imported into this function, by environment.
    thunk_refs: HashMap<usize, FuncRef>,
}

impl<'a, 'b, M: Module> FnCtx<'a, 'b, M> {
    pub(super) fn new(
        module: &'a mut M,
        builder: FunctionBuilder<'b>,
        symbols: &'a SymbolTable,
        program: &'a ProgramInfo,
    ) -> Self {
        let ptr = module.target_config().pointer_type();
        Self {
            module,
            builder,
            symbols,
            program,
            ptr,
            vars: HashMap::new(),
            scope: 0,
            frames: Vec::new(),
            rt_refs: vec![None; Rt::ALL.len()],
            fn_refs: HashMap::new(),
            thunk_refs: HashMap::new(),
        }
    }

    // ------------------------------------------------------------------
    // Errors and types
    // ------------------------------------------------------------------

    /// A codegen error at `span`.
    pub(super) fn fail<T>(&self, span: Span, msg: impl AsRef<str>) -> Result<T, CompileError> {
        Err(CompileError::codegen(msg.as_ref(), span))
    }

    /// Resolve every alias in `ty` as seen from `scope`.
    pub(super) fn resolve_in(
        &self,
        ty: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<DataType, CompileError> {
        resolve_type(ty, self.symbols, scope)
            .map(crate::semantic::set_checking::erase_constraints)
            .map_err(|e| CompileError::codegen(&format!("cannot resolve type {ty}: {e}"), span))
    }

    /// Resolve every alias in `ty` as seen from the current scope.
    pub(super) fn resolve(&self, ty: &DataType, span: Span) -> Result<DataType, CompileError> {
        self.resolve_in(ty, self.scope, span)
    }

    /// The Cranelift type a value of resolved type `ty` is held in.
    pub(super) fn cl_type(&self, ty: &DataType, span: Span) -> Result<Type, CompileError> {
        data_type_to_cranelift_type(ty, self.ptr)
            .ok_or_else(|| CompileError::codegen(&format!("type {ty} has no runtime value"), span))
    }

    /// The runtime type tag of resolved type `ty`.
    pub(super) fn type_tag(&self, ty: &DataType, span: Span) -> Result<i8, CompileError> {
        data_type_to_type_tag(ty).ok_or_else(|| {
            CompileError::codegen(&format!("type {ty} has no runtime type tag"), span)
        })
    }

    /// The value of an operand that must have one.
    pub(super) fn value_of(
        &self,
        operand: &Operand,
        span: Span,
        what: &str,
    ) -> Result<Value, CompileError> {
        operand
            .value
            .ok_or_else(|| CompileError::codegen(&format!("{what} has no value (type Unit)"), span))
    }

    /// Compile `expr` and require a value.
    pub(super) fn compile_value(
        &mut self,
        expr: &Expr,
        what: &str,
    ) -> Result<Operand, CompileError> {
        let operand = self.compile(expr)?;
        self.value_of(&operand, expr.span(), what)?;
        Ok(operand)
    }

    // ------------------------------------------------------------------
    // Runtime and user function references
    // ------------------------------------------------------------------

    /// The reference to runtime function `rt`, imported on first use.
    pub(super) fn rt(&mut self, rt: Rt) -> FuncRef {
        let i = rt as usize;
        if let Some(func_ref) = self.rt_refs[i] {
            return func_ref;
        }
        let func_ref = self
            .module
            .declare_func_in_func(self.program.runtime[i], self.builder.func);
        self.rt_refs[i] = Some(func_ref);
        func_ref
    }

    /// Call runtime function `rt`; the first result, if it has one.
    pub(super) fn call_rt(&mut self, rt: Rt, args: &[Value]) -> Option<Value> {
        let func_ref = self.rt(rt);
        let inst = self.builder.ins().call(func_ref, args);
        self.builder.inst_results(inst).first().copied()
    }

    /// Call runtime function `rt` and require a result.
    pub(super) fn call_rt_value(
        &mut self,
        rt: Rt,
        args: &[Value],
        span: Span,
    ) -> Result<Value, CompileError> {
        self.call_rt(rt, args)
            .ok_or_else(|| CompileError::codegen(&format!("{} returns no value", rt.name()), span))
    }

    /// Call a runtime predicate (`-> i8`) and widen the result to a Lift `Bool`.
    pub(super) fn call_rt_bool(
        &mut self,
        rt: Rt,
        args: &[Value],
        span: Span,
    ) -> Result<Value, CompileError> {
        let result = self.call_rt_value(rt, args, span)?;
        Ok(self.builder.ins().uextend(types::I64, result))
    }

    /// The user function whose lambda has environment `env`.
    pub(super) fn fn_info(&self, env: usize, span: Span) -> Result<&'a FnInfo, CompileError> {
        self.program.functions.get(&env).ok_or_else(|| {
            CompileError::codegen(&format!("function (scope {env}) was not declared"), span)
        })
    }

    /// The reference to the body of the user function with environment
    /// `env`, imported on first use.
    pub(super) fn user_ref(&mut self, env: usize, span: Span) -> Result<FuncRef, CompileError> {
        if let Some(func_ref) = self.fn_refs.get(&env) {
            return Ok(*func_ref);
        }
        let func_id = self.fn_info(env, span)?.func_id;
        let func_ref = self.module.declare_func_in_func(func_id, self.builder.func);
        self.fn_refs.insert(env, func_ref);
        Ok(func_ref)
    }

    /// The reference to the thunk of the user function with environment
    /// `env`, imported on first use.
    pub(super) fn thunk_ref(&mut self, env: usize, span: Span) -> Result<FuncRef, CompileError> {
        if let Some(func_ref) = self.thunk_refs.get(&env) {
            return Ok(*func_ref);
        }
        let thunk_id = self.fn_info(env, span)?.thunk_id;
        let func_ref = self
            .module
            .declare_func_in_func(thunk_id, self.builder.func);
        self.thunk_refs.insert(env, func_ref);
        Ok(func_ref)
    }

    // ------------------------------------------------------------------
    // Reference counting
    // ------------------------------------------------------------------

    /// The retain and release runtime functions of a heap type.
    fn refcount_fns(ty: &DataType) -> Option<(Rt, Rt)> {
        Some(match ty {
            DataType::Str => (Rt::StrRetain, Rt::StrRelease),
            DataType::List { .. } => (Rt::ListRetain, Rt::ListRelease),
            DataType::Map { .. } => (Rt::MapRetain, Rt::MapRelease),
            DataType::Range => (Rt::RangeRetain, Rt::RangeRelease),
            DataType::Set { .. } => (Rt::SetRetain, Rt::SetRelease),
            DataType::Struct(_) | DataType::Enum(_) => (Rt::StructRetain, Rt::StructRelease),
            DataType::Fn { .. } => (Rt::ClosureRetain, Rt::ClosureRelease),
            _ => return None,
        })
    }

    /// Retain a value of heap type `ty`; a no-op for other types.
    pub(super) fn emit_retain(&mut self, value: Value, ty: &DataType) {
        if let Some((retain, _)) = Self::refcount_fns(ty) {
            self.call_rt(retain, &[value]);
        }
    }

    /// Release a value of heap type `ty`; a no-op for other types.
    pub(super) fn emit_release(&mut self, value: Value, ty: &DataType) {
        if let Some((_, release)) = Self::refcount_fns(ty) {
            self.call_rt(release, &[value]);
        }
    }

    /// Release an operand's value if it is an owned heap value (it is being
    /// discarded or has been consumed).
    pub(super) fn release_owned(&mut self, operand: &Operand) -> Result<(), CompileError> {
        if operand.is_owned_heap() {
            let value = self.value_of(operand, Span::NONE, "operand")?;
            self.emit_release(value, &operand.ty);
        }
        Ok(())
    }

    /// Turn a borrowed heap operand into an owned one by retaining it, so it
    /// can be stored or returned. Other operands are returned unchanged.
    pub(super) fn make_owned(&mut self, operand: Operand) -> Result<Operand, CompileError> {
        if operand.is_borrowed_heap() {
            let value = self.value_of(&operand, Span::NONE, "operand")?;
            self.emit_retain(value, &operand.ty);
            return Ok(Operand {
                ownership: Ownership::Owned,
                ..operand
            });
        }
        Ok(operand)
    }

    // ------------------------------------------------------------------
    // Scopes and variables
    // ------------------------------------------------------------------

    /// Open a scope: variables declared from now on belong to it.
    pub(super) fn push_frame(&mut self) {
        self.frames.push(Vec::new());
    }

    /// Close the innermost scope: release the heap variables it declared
    /// (newest first) and forget them.
    pub(super) fn pop_frame(&mut self) -> Result<(), CompileError> {
        let frame = self
            .frames
            .pop()
            .ok_or_else(|| CompileError::codegen("scope frame underflow", Span::NONE))?;
        for index in frame.into_iter().rev() {
            let Some(var) = self.vars.remove(&index) else {
                continue;
            };
            if !var.is_param && is_heap_type(&var.ty) {
                let value = self.builder.ins().stack_load(var.cl_ty, var.slot, 0);
                self.emit_release(value, &var.ty);
            }
        }
        Ok(())
    }

    /// Give symbol `index` a fresh stack slot holding `value`, owned by the
    /// innermost scope unless `is_param`.
    pub(super) fn declare_var(
        &mut self,
        index: (usize, usize),
        ty: DataType,
        value: Value,
        is_param: bool,
        span: Span,
    ) -> Result<(), CompileError> {
        if self.vars.contains_key(&index) {
            return self.fail(span, format!("variable slot {index:?} declared twice"));
        }
        let cl_ty = self.cl_type(&ty, span)?;
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            8,
            0,
        ));
        self.builder.ins().stack_store(value, slot, 0);
        self.vars.insert(
            index,
            VarInfo {
                slot,
                ty,
                cl_ty,
                is_param,
            },
        );
        if let Some(frame) = self.frames.last_mut() {
            frame.push(index);
        }
        Ok(())
    }

    /// The slot of symbol `index`, which must be in scope.
    pub(super) fn var(
        &self,
        index: (usize, usize),
        name: &str,
        span: Span,
    ) -> Result<VarInfo, CompileError> {
        self.vars.get(&index).cloned().ok_or_else(|| {
            CompileError::codegen(&format!("variable '{name}' is not in scope here"), span)
        })
    }

    /// Load the value of symbol `index` (borrowed from its slot).
    pub(super) fn load_var(
        &mut self,
        index: (usize, usize),
        name: &str,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let var = self.var(index, name, span)?;
        let value = self.builder.ins().stack_load(var.cl_ty, var.slot, 0);
        Ok(Operand::borrowed(value, var.ty))
    }

    // ------------------------------------------------------------------
    // Value representation at runtime boundaries
    // ------------------------------------------------------------------

    /// The `i64` the runtime stores for a value of resolved type `ty` (a
    /// collection element, struct field, capture or `contains` argument):
    /// the bits of a float, everything else unchanged.
    pub(super) fn pack_runtime_value(&mut self, value: Value, ty: &DataType) -> Value {
        if matches!(ty, DataType::Flt) {
            self.builder
                .ins()
                .bitcast(types::I64, MemFlags::new(), value)
        } else {
            value
        }
    }

    /// The value of resolved type `ty` held in the `i64` the runtime handed
    /// back: floats are reinterpreted, everything else is unchanged.
    pub(super) fn unpack_runtime_value(&mut self, value: Value, ty: &DataType) -> Value {
        if matches!(ty, DataType::Flt) {
            self.builder
                .ins()
                .bitcast(types::F64, MemFlags::new(), value)
        } else {
            value
        }
    }

    // ------------------------------------------------------------------
    // Dispatcher
    // ------------------------------------------------------------------

    /// Compile one expression.
    pub(super) fn compile(&mut self, expr: &Expr) -> Result<Operand, CompileError> {
        let span = expr.span();
        match expr {
            Expr::Literal { value, .. } => self.compile_literal(value, span),
            Expr::BinaryExpr {
                left, op, right, ..
            } => self.compile_binary(left, op, right, span),
            Expr::UnaryExpr { op, expr, .. } => self.compile_unary(op, expr, span),
            Expr::Output { data, .. } => self.compile_output(data),
            Expr::Program {
                body, environment, ..
            }
            | Expr::Block {
                body, environment, ..
            } => self.compile_body(body, *environment),
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => self.compile_if(cond, then, final_else, span),
            Expr::While { cond, body, .. } => self.compile_while(cond, body),
            Expr::For {
                source,
                body,
                index,
                element_type,
                span,
                ..
            } => self.compile_for(source, body, *index, element_type, *span),
            Expr::Let {
                index,
                data_type,
                value,
                var_name,
                ..
            } => self.compile_let(*index, var_name, data_type, value, span),
            Expr::Variable { name, index, .. } => self.compile_variable(*index, name, span),
            Expr::Assign {
                name, value, index, ..
            } => self.compile_assign(*index, name, value, span),
            Expr::ListLiteral {
                data_type, data, ..
            } => self.compile_list_literal(data_type, data, span),
            Expr::MapLiteral {
                key_type,
                value_type,
                data,
                ..
            } => self.compile_map_literal(key_type, value_type, data, span),
            Expr::Index { expr, index, .. } => self.compile_index(expr, index, span),
            Expr::Len { expr, .. } => self.compile_len(expr, span),
            Expr::MethodCall {
                receiver,
                method_name,
                fn_index,
                args,
                ..
            } => self.compile_method_call(receiver, method_name, *fn_index, args, span),
            Expr::StructLiteral {
                type_name, fields, ..
            } => self.compile_struct_literal(type_name, fields, span),
            Expr::EnumLiteral {
                type_name,
                variant_name,
                fields,
                ..
            } => self.compile_enum_literal(type_name, variant_name, fields, span),
            Expr::Match { value, arms, .. } => self.compile_match(value, arms, span),
            Expr::FieldAccess {
                expr, field_name, ..
            } => self.compile_field_access(expr, field_name, span),
            Expr::FieldAssign {
                expr,
                field_name,
                value,
                ..
            } => self.compile_field_assign(expr, field_name, value, span),
            Expr::Call {
                fn_name,
                args,
                index,
                ..
            } => self.compile_call(fn_name, *index, args, span),
            Expr::Lambda { environment, .. } => self.materialize_closure(*environment, span),
            // Definitions are compiled ahead of the bodies that contain
            // them (see `compile_functions`) and have no value.
            Expr::DefineFunction { .. } | Expr::DefineType { .. } | Expr::Unit => {
                Ok(Operand::unit())
            }
        }
    }
}

/// Pre-order walk over every node of `expr`, nested function bodies
/// included.
pub(super) fn visit<'e>(expr: &'e Expr, f: &mut dyn FnMut(&'e Expr)) {
    f(expr);
    expr.for_each_child(&mut |child| visit(child, f));
}
