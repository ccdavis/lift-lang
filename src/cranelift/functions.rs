//! Functions: collecting every lambda in the program, capture analysis,
//! declaring and compiling bodies and thunks, direct and indirect calls,
//! method calls, and materialising closures.
//!
//! Every function — a named `function`, a method, or an anonymous `Lambda`
//! — is compiled once as a body `(params..., captures...) -> ret` and once
//! as a thunk `(closure, params...) -> ret` that unpacks the captures from a
//! closure record and calls the body. Direct calls go to the body and pass
//! the captures from the caller's slots; a function used as a value becomes
//! a closure record over its thunk, and calls through an `Fn` value go
//! through the thunk. Functions are keyed by their lambda's environment
//! scope, which is unique, so same-named functions in different scopes do
//! not collide.

use super::codegen::{visit, Capture, CodeGenerator, FnCtx, FnInfo, FnParam};
use super::runtime::Rt;
use super::types::{data_type_to_cranelift_type, Operand};
use crate::compile_types::is_heap_type;
use crate::semantic::{resolve_type, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, Function, KeywordArg, Span};
use cranelift::prelude::*;
use cranelift_module::{Linkage, Module};
use std::collections::{BTreeSet, HashMap};

/// A function found in the program, before it is declared.
struct LambdaDef<'e> {
    env: usize,
    name: String,
    function: &'e Function,
    span: Span,
}

impl LambdaDef<'_> {
    /// The unique name of the body in the module.
    fn mangled(&self) -> String {
        format!("{}__env{}", self.name, self.env)
    }
}

/// Every function in `expr` (named, method or anonymous, at any depth), in
/// source order.
fn collect_lambdas<'e>(expr: &'e Expr, out: &mut Vec<LambdaDef<'e>>) {
    match expr {
        Expr::DefineFunction {
            fn_name,
            value,
            span,
            ..
        } => match value.as_ref() {
            Expr::Lambda {
                value: function,
                environment,
                ..
            } => {
                out.push(LambdaDef {
                    env: *environment,
                    name: fn_name.clone(),
                    function,
                    span: *span,
                });
                collect_lambdas(&function.body, out);
            }
            other => collect_lambdas(other, out),
        },
        Expr::Lambda {
            value: function,
            environment,
            span,
        } => {
            out.push(LambdaDef {
                env: *environment,
                name: "lambda".to_string(),
                function,
                span: *span,
            });
            collect_lambdas(&function.body, out);
        }
        _ => expr.for_each_child(&mut |child| collect_lambdas(child, out)),
    }
}

/// The `Function` of the function symbol at `index`, if it is one.
fn function_at(symbols: &SymbolTable, index: (usize, usize)) -> Option<(&Function, usize)> {
    let lambda = match symbols.get_symbol_value(&index)? {
        Expr::DefineFunction { value, .. } => value.as_ref(),
        other => other,
    };
    match lambda {
        Expr::Lambda {
            value, environment, ..
        } => Some((value, *environment)),
        _ => None,
    }
}

/// The environment scope of the user function at symbol `index`, or `None`
/// for a built-in method or a variable.
fn user_function_env(symbols: &SymbolTable, index: (usize, usize)) -> Option<usize> {
    match function_at(symbols, index) {
        Some((function, env)) if function.builtin.is_none() => Some(env),
        _ => None,
    }
}

/// What a function body refers to outside itself: variables (candidate
/// captures) and other user functions (whose captures it inherits).
#[derive(Default)]
struct References {
    variables: BTreeSet<(usize, usize)>,
    functions: BTreeSet<usize>,
}

impl References {
    /// Note a reference to symbol `index` from inside the lambda with
    /// environment `env`.
    fn note(&mut self, symbols: &SymbolTable, env: usize, index: (usize, usize)) {
        if symbols.is_function(&index) {
            if let Some(callee_env) = user_function_env(symbols, index) {
                self.functions.insert(callee_env);
            }
        } else if !symbols.scope_is_within(index.0, env) {
            self.variables.insert(index);
        }
    }
}

/// The variables and functions a lambda with environment `env` refers to,
/// nested function bodies included. A variable counts only when it lives
/// outside the lambda's own scope subtree; a reference to a function symbol
/// (a call or a use as a value) brings that function's captures along.
fn references(body: &Expr, env: usize, symbols: &SymbolTable) -> References {
    let mut refs = References::default();
    visit(body, &mut |node| match node {
        Expr::Variable { index, .. }
        | Expr::Call { index, .. }
        | Expr::Assign { index, .. }
        | Expr::FieldAssign { index, .. } => refs.note(symbols, env, *index),
        Expr::MethodCall { fn_index, .. } => refs.note(symbols, env, *fn_index),
        Expr::Lambda { environment, .. } => {
            refs.functions.insert(*environment);
        }
        _ => {}
    });
    refs
}

/// The captures of every function: its own outside references plus, to a
/// fixed point, those of every function it refers to that are not visible
/// from inside it.
fn analyze_captures(
    defs: &[LambdaDef<'_>],
    symbols: &SymbolTable,
) -> HashMap<usize, Vec<(usize, usize)>> {
    let refs: HashMap<usize, References> = defs
        .iter()
        .map(|def| (def.env, references(&def.function.body, def.env, symbols)))
        .collect();
    let mut captures: HashMap<usize, BTreeSet<(usize, usize)>> = refs
        .iter()
        .map(|(env, r)| (*env, r.variables.clone()))
        .collect();
    loop {
        let mut changed = false;
        for def in defs {
            let inherited: Vec<(usize, usize)> = refs[&def.env]
                .functions
                .iter()
                .filter(|callee| **callee != def.env)
                .flat_map(|callee| captures.get(callee).into_iter().flatten().copied())
                .filter(|index| !symbols.scope_is_within(index.0, def.env))
                .collect();
            let own = captures.entry(def.env).or_default();
            for index in inherited {
                changed |= own.insert(index);
            }
        }
        if !changed {
            break;
        }
    }
    captures
        .into_iter()
        .map(|(env, set)| (env, set.into_iter().collect()))
        .collect()
}

/// The Cranelift type of a value of resolved type `ty`, as a codegen error
/// at `span` when it has none.
fn value_type<M: Module>(module: &M, ty: &DataType, span: Span) -> Result<Type, CompileError> {
    data_type_to_cranelift_type(ty, module.target_config().pointer_type())
        .ok_or_else(|| CompileError::codegen(&format!("type {ty} has no runtime value"), span))
}

/// The signature `(closure, params...) -> ret` of an `Fn` value — the
/// thunk's signature, and the one indirect calls use. `declare_function`
/// derives a body's signature the same way (minus the closure, plus the
/// captures), so all three agree on how a `Unit` result is passed: not at
/// all.
fn fn_value_signature<M: Module>(
    module: &M,
    params: &[DataType],
    ret: &DataType,
    span: Span,
) -> Result<Signature, CompileError> {
    let mut sig = module.make_signature();
    sig.params
        .push(AbiParam::new(module.target_config().pointer_type()));
    for p in params {
        sig.params.push(AbiParam::new(value_type(module, p, span)?));
    }
    if !matches!(ret, DataType::Unit) {
        sig.returns
            .push(AbiParam::new(value_type(module, ret, span)?));
    }
    Ok(sig)
}

impl<M: Module> CodeGenerator<'_, M> {
    /// Find, analyse, declare and compile every function in `expr`.
    pub(super) fn compile_functions(
        &mut self,
        expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<(), CompileError> {
        let mut defs = Vec::new();
        collect_lambdas(expr, &mut defs);
        let captures = analyze_captures(&defs, symbols);

        // Declare everything first so bodies can call each other in any order.
        for def in &defs {
            let info = self.declare_function(def, captures.get(&def.env), symbols)?;
            self.program.functions.insert(def.env, info);
        }
        for def in &defs {
            self.compile_function_body(def, symbols)?;
            self.compile_thunk(def, symbols)?;
        }
        Ok(())
    }

    /// Declare the body and thunk of `def` in the module.
    fn declare_function(
        &mut self,
        def: &LambdaDef<'_>,
        captures: Option<&Vec<(usize, usize)>>,
        symbols: &SymbolTable,
    ) -> Result<FnInfo, CompileError> {
        let resolve = |ty: &DataType, scope: usize| {
            resolve_type(ty, symbols, scope)
                .map(crate::semantic::set_checking::erase_constraints)
                .map_err(|e| {
                    CompileError::codegen(&format!("in function '{}': {e}", def.name), def.span)
                })
        };
        let params = def
            .function
            .params
            .iter()
            .map(|p| {
                Ok(FnParam {
                    name: p.name.clone(),
                    index: p.index,
                    ty: resolve(&p.data_type, def.env)?,
                    copy: p.copy,
                })
            })
            .collect::<Result<Vec<_>, CompileError>>()?;
        let captures = captures
            .into_iter()
            .flatten()
            .map(|&index| {
                let declared = symbols.get_symbol_type(&index).ok_or_else(|| {
                    CompileError::codegen(
                        &format!(
                            "in function '{}': captured symbol {index:?} has no type",
                            def.name
                        ),
                        def.span,
                    )
                })?;
                Ok(Capture {
                    index,
                    ty: resolve(&declared, index.0)?,
                })
            })
            .collect::<Result<Vec<_>, CompileError>>()?;
        let ret = resolve(&def.function.return_type, def.env)?;

        let mut sig = self.module.make_signature();
        for ty in params
            .iter()
            .map(|p| &p.ty)
            .chain(captures.iter().map(|c| &c.ty))
        {
            sig.params
                .push(AbiParam::new(value_type(&*self.module, ty, def.span)?));
        }
        if !matches!(ret, DataType::Unit) {
            sig.returns
                .push(AbiParam::new(value_type(&*self.module, &ret, def.span)?));
        }
        let param_types: Vec<DataType> = params.iter().map(|p| p.ty.clone()).collect();
        let thunk_sig = fn_value_signature(&*self.module, &param_types, &ret, def.span)?;

        let mangled = def.mangled();
        let mut declare = |name: &str, sig: &Signature| {
            self.module
                .declare_function(name, Linkage::Local, sig)
                .map_err(|e| {
                    CompileError::codegen(&format!("cannot declare {name}: {e}"), def.span)
                })
        };
        let func_id = declare(&mangled, &sig)?;
        let thunk_id = declare(&format!("{mangled}__thunk"), &thunk_sig)?;
        Ok(FnInfo {
            env: def.env,
            display_name: def.name.clone(),
            func_id,
            thunk_id,
            sig,
            params,
            captures,
            ret,
        })
    }

    /// Compile the body of `def`: parameters and captures become slots that
    /// the body borrows (a `cpy` heap parameter is retained and owned), the
    /// body block yields an owned value, and that value is returned.
    fn compile_function_body(
        &mut self,
        def: &LambdaDef<'_>,
        symbols: &SymbolTable,
    ) -> Result<(), CompileError> {
        let info = self.program.functions[&def.env].clone();
        let body = &def.function.body;
        let span = def.span;
        self.build_function(
            symbols,
            info.sig.clone(),
            &def.mangled(),
            info.func_id,
            |cg| {
                let entry = cg.builder.create_block();
                cg.builder.append_block_params_for_function_params(entry);
                cg.builder.switch_to_block(entry);
                cg.builder.seal_block(entry);
                cg.scope = info.env;
                let block_params = cg.builder.block_params(entry).to_vec();

                // The function's own scope holds its parameters and captures;
                // only `cpy` parameters are owned and released at exit.
                cg.push_frame();
                let mut values = block_params.into_iter();
                for p in &info.params {
                    let value = values.next().expect("one block param per parameter");
                    if p.copy && is_heap_type(&p.ty) {
                        cg.emit_retain(value, &p.ty);
                    }
                    cg.declare_var(p.index, p.ty.clone(), value, !p.copy, span)?;
                }
                for c in &info.captures {
                    let value = values.next().expect("one block param per capture");
                    cg.declare_var(c.index, c.ty.clone(), value, true, span)?;
                }

                let result = cg.compile(body)?;
                let result = cg.make_owned(result)?;
                cg.pop_frame()?;
                if matches!(info.ret, DataType::Unit) {
                    // A Unit function has nothing to return; a value the body
                    // happens to produce is discarded.
                    cg.release_owned(&result)?;
                    cg.builder.ins().return_(&[]);
                } else {
                    let value = cg.value_of(&result, span, "the function body")?;
                    cg.builder.ins().return_(&[value]);
                }
                Ok(())
            },
        )
    }

    /// Compile the thunk of `def`: load each capture from the closure
    /// record and call the body with the visible arguments followed by the
    /// captures.
    fn compile_thunk(
        &mut self,
        def: &LambdaDef<'_>,
        symbols: &SymbolTable,
    ) -> Result<(), CompileError> {
        let info = self.program.functions[&def.env].clone();
        let param_types: Vec<DataType> = info.params.iter().map(|p| p.ty.clone()).collect();
        let sig = fn_value_signature(&*self.module, &param_types, &info.ret, def.span)?;
        let name = format!("{}__thunk", def.mangled());
        let span = def.span;
        self.build_function(symbols, sig, &name, info.thunk_id, |cg| {
            let entry = cg.builder.create_block();
            cg.builder.append_block_params_for_function_params(entry);
            cg.builder.switch_to_block(entry);
            cg.builder.seal_block(entry);
            let block_params = cg.builder.block_params(entry).to_vec();
            let closure = block_params[0];
            let mut args: Vec<Value> = block_params[1..].to_vec();
            for (i, c) in info.captures.iter().enumerate() {
                let i = cg.builder.ins().iconst(types::I64, i as i64);
                let raw = cg.call_rt_value(Rt::ClosureGetCapture, &[closure, i], span)?;
                args.push(cg.unpack_runtime_value(raw, &c.ty));
            }
            let body_ref = cg.user_ref(info.env, span)?;
            let call = cg.builder.ins().call(body_ref, &args);
            let results = cg.builder.inst_results(call).to_vec();
            cg.builder.ins().return_(&results);
            Ok(())
        })
    }
}

impl<'a, M: Module> FnCtx<'a, '_, M> {
    /// The environment scope of the user function at symbol `index`.
    pub(super) fn function_env(
        &self,
        index: (usize, usize),
        name: &str,
        span: Span,
    ) -> Result<usize, CompileError> {
        user_function_env(self.symbols, index).ok_or_else(|| {
            CompileError::codegen(&format!("'{name}' is not a user-defined function"), span)
        })
    }

    /// The `Function` of the callee at symbol `index`.
    fn callee(
        &self,
        index: (usize, usize),
        name: &str,
        span: Span,
    ) -> Result<&'a Function, CompileError> {
        match function_at(self.symbols, index) {
            Some((function, _)) => Ok(function),
            None => self.fail(span, format!("'{name}' is not a function")),
        }
    }

    /// Evaluate `args` in source order.
    fn compile_args(&mut self, args: &[KeywordArg]) -> Result<Vec<Option<Operand>>, CompileError> {
        args.iter()
            .map(|arg| {
                self.compile_value(&arg.value, &format!("argument '{}'", arg.name))
                    .map(Some)
            })
            .collect()
    }

    /// Reorder evaluated arguments into parameter order. The checker has
    /// validated the names. `receiver` is a method receiver that binds to
    /// `self` without appearing among `args`.
    fn bind_by_name(
        &self,
        param_names: impl Iterator<Item = &'a str>,
        args: &[KeywordArg],
        mut evaluated: Vec<Option<Operand>>,
        mut receiver: Option<Operand>,
        span: Span,
    ) -> Result<Vec<Operand>, CompileError> {
        param_names
            .map(|name| {
                if name == "self" {
                    if let Some(receiver) = receiver.take() {
                        return Ok(receiver);
                    }
                }
                let position = args.iter().position(|a| a.name == name).ok_or_else(|| {
                    CompileError::codegen(&format!("missing argument '{name}'"), span)
                })?;
                evaluated[position].take().ok_or_else(|| {
                    CompileError::codegen(&format!("argument '{name}' bound twice"), span)
                })
            })
            .collect()
    }

    /// `f(a: x, b: y)` — a call to a declared function or method (UFCS when
    /// an argument is named `self`), or a labeled call through an
    /// `Fn`-typed variable.
    pub(super) fn compile_call(
        &mut self,
        fn_name: &str,
        index: (usize, usize),
        args: &[KeywordArg],
        span: Span,
    ) -> Result<Operand, CompileError> {
        if !self.symbols.is_function(&index) {
            return self.compile_indirect_call(fn_name, index, args, span);
        }
        let callee = self.callee(index, fn_name, span)?;
        let mut evaluated = self.compile_args(args)?;
        if let Some(builtin) = &callee.builtin {
            let position = args.iter().position(|a| a.name == "self").ok_or_else(|| {
                CompileError::codegen(
                    &format!("built-in '{fn_name}' called without a receiver"),
                    span,
                )
            })?;
            let receiver = evaluated[position].take().expect("receiver evaluated once");
            let names = callee.params.iter().skip(1).map(|p| p.name.as_str());
            let bound = self.bind_by_name(names, args, evaluated, None, span)?;
            return self.compile_builtin(builtin, receiver, bound, span);
        }
        let env = self.function_env(index, fn_name, span)?;
        let names = callee.params.iter().map(|p| p.name.as_str());
        let bound = self.bind_by_name(names, args, evaluated, None, span)?;
        self.call_user_function(env, bound, span)
    }

    /// `receiver.m(a: x)` — a built-in or user method; the receiver binds
    /// to `self`.
    pub(super) fn compile_method_call(
        &mut self,
        receiver: &Expr,
        method_name: &str,
        fn_index: (usize, usize),
        args: &[KeywordArg],
        span: Span,
    ) -> Result<Operand, CompileError> {
        let callee = self.callee(fn_index, method_name, span)?;
        let receiver = self.compile_value(receiver, "the method receiver")?;
        let evaluated = self.compile_args(args)?;
        if let Some(builtin) = &callee.builtin {
            let names = callee.params.iter().skip(1).map(|p| p.name.as_str());
            let bound = self.bind_by_name(names, args, evaluated, None, span)?;
            return self.compile_builtin(builtin, receiver, bound, span);
        }
        let env = self.function_env(fn_index, method_name, span)?;
        let names = callee.params.iter().map(|p| p.name.as_str());
        let bound = self.bind_by_name(names, args, evaluated, Some(receiver), span)?;
        self.call_user_function(env, bound, span)
    }

    /// Call the body of user function `env` with `bound` (in parameter
    /// order), passing its captures from the current scope. Owned arguments
    /// are released after the call; the result is owned.
    fn call_user_function(
        &mut self,
        env: usize,
        bound: Vec<Operand>,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let info = self.fn_info(env, span)?;
        let mut args: Vec<Value> = Vec::with_capacity(bound.len() + info.captures.len());
        for operand in &bound {
            args.push(self.value_of(operand, span, "argument")?);
        }
        for c in &info.captures {
            let captured = self.load_capture(c, &info.display_name, span)?;
            args.push(captured);
        }
        let func_ref = self.user_ref(env, span)?;
        let call = self.builder.ins().call(func_ref, &args);
        let result = self.builder.inst_results(call).first().copied();
        for operand in &bound {
            self.release_owned(operand)?;
        }
        Ok(match result {
            Some(v) => Operand::owned(v, info.ret.clone()),
            None => Operand::unit(),
        })
    }

    /// The current value of capture `c` of function `owner`, which must be
    /// in scope here (a local, a parameter, or a capture of this function).
    fn load_capture(
        &mut self,
        c: &Capture,
        owner: &str,
        span: Span,
    ) -> Result<Value, CompileError> {
        let name = self
            .symbols
            .symbol_name(&c.index)
            .unwrap_or("?")
            .to_string();
        let captured = self.load_var(c.index, &name, span).map_err(|_| {
            CompileError::codegen(
                &format!("capture '{name}' of '{owner}' is not visible here"),
                span,
            )
        })?;
        self.value_of(&captured, span, "capture")
    }

    /// A labeled call through the closure held by variable `index`.
    fn compile_indirect_call(
        &mut self,
        fn_name: &str,
        index: (usize, usize),
        args: &[KeywordArg],
        span: Span,
    ) -> Result<Operand, CompileError> {
        let closure = self.load_var(index, fn_name, span)?;
        let DataType::Fn {
            params,
            return_type,
        } = closure.ty.clone()
        else {
            return self.fail(
                span,
                format!("'{fn_name}' is not a function; it has type {}", closure.ty),
            );
        };
        if args.len() != params.len() {
            return self.fail(
                span,
                format!(
                    "'{fn_name}' takes {} arguments, got {}",
                    params.len(),
                    args.len()
                ),
            );
        }
        let closure_ptr = self.value_of(&closure, span, "callee")?;
        let evaluated: Vec<Operand> = self.compile_args(args)?.into_iter().flatten().collect();
        let mut call_args = vec![closure_ptr];
        for param in &params {
            let position = args
                .iter()
                .position(|arg| arg.name == param.name)
                .ok_or_else(|| {
                    CompileError::codegen(
                        &format!("missing argument '{}' for '{fn_name}'", param.name),
                        span,
                    )
                })?;
            let operand = &evaluated[position];
            call_args.push(self.value_of(operand, span, "argument")?);
        }
        let fn_ptr = self.call_rt_value(Rt::ClosureGetFn, &[closure_ptr], span)?;
        let param_types: Vec<DataType> = params.iter().map(|p| p.data_type.clone()).collect();
        let sig = fn_value_signature(&*self.module, &param_types, &return_type, span)?;
        let sig_ref = self.builder.import_signature(sig);
        let call = self
            .builder
            .ins()
            .call_indirect(sig_ref, fn_ptr, &call_args);
        let result = self.builder.inst_results(call).first().copied();
        for operand in &evaluated {
            self.release_owned(operand)?;
        }
        Ok(match result {
            Some(v) => Operand::owned(v, *return_type),
            None => Operand::unit(),
        })
    }

    /// A closure record over the function with environment `env`: its
    /// thunk plus the current values of its captures (the record retains
    /// heap captures). Owned.
    pub(super) fn materialize_closure(
        &mut self,
        env: usize,
        span: Span,
    ) -> Result<Operand, CompileError> {
        let info = self.fn_info(env, span)?;
        let thunk_ref = self.thunk_ref(env, span)?;
        let thunk_addr = self.builder.ins().func_addr(self.ptr, thunk_ref);
        let n = self
            .builder
            .ins()
            .iconst(types::I64, info.captures.len() as i64);
        let closure = self.call_rt_value(Rt::ClosureNew, &[thunk_addr, n], span)?;
        for (i, c) in info.captures.iter().enumerate() {
            let raw = self.load_capture(c, &info.display_name, span)?;
            let value = self.pack_runtime_value(raw, &c.ty);
            let tag = self.type_tag(&c.ty, span)?;
            let i = self.builder.ins().iconst(types::I64, i as i64);
            let tag = self.builder.ins().iconst(types::I8, i64::from(tag));
            self.call_rt(Rt::ClosureSetCapture, &[closure, i, value, tag]);
        }
        Ok(Operand::owned(closure, info.fn_type()))
    }
}
