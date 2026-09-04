// Core code generation struct and main compilation methods

use super::types::{resolve_type_alias, VarInfo};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr};
use cranelift::prelude::*;
use cranelift_codegen::ir::FuncRef;
use cranelift_module::{FuncId, Module};
use std::collections::HashMap;

/// Main code generator for Cranelift
pub struct CodeGenerator<'a, M: Module> {
    pub(super) module: &'a mut M,
    pub(super) builder_context: FunctionBuilderContext,
    pub(super) ctx: codegen::Context,

    // Variable management: maps Lift variable names to stack slot and type info
    pub(super) variables: HashMap<String, VarInfo>,

    // Runtime function references
    pub(super) runtime_funcs: HashMap<String, FuncId>,

    // User-defined function references: maps function names to FuncId
    pub(super) function_refs: HashMap<String, FuncId>,

    // Signatures for declared functions, keyed by name. Populated alongside
    // `function_refs` so the body-compile pass can pick the same Signature up
    // without recomputing it. Two-phase declare-then-compile means a function
    // body can reference any other function (named or anonymous) regardless
    // of compile order.
    pub(super) function_sigs: HashMap<String, cranelift::prelude::Signature>,

    // Anonymous-lambda map: lambda's `environment` scope ID → generated
    // function name (e.g. `__lambda_0`). Populated in compile_program after
    // walking the AST; consumed by Lambda-as-value compilation in Phase 3.
    pub(super) anonymous_lambdas: HashMap<usize, String>,

    // Closure-capture table: function name → its (capture_name, capture_type)
    // hidden parameters. Populated in compile_program by free-variable
    // analysis + transitive-capture fixed-point. compile_user_function
    // appends these to each function's signature; compile_function_call
    // appends the corresponding values at every call site.
    pub(super) function_captures: HashMap<String, Vec<(String, DataType)>>,
}

impl<'a, M: Module> CodeGenerator<'a, M> {
    /// Create a new code generator
    pub fn new(module: &'a mut M) -> Self {
        let ctx = module.make_context();
        Self {
            module,
            builder_context: FunctionBuilderContext::new(),
            ctx,
            variables: HashMap::new(),
            runtime_funcs: HashMap::new(),
            function_refs: HashMap::new(),
            function_sigs: HashMap::new(),
            anonymous_lambdas: HashMap::new(),
            function_captures: HashMap::new(),
        }
    }

    /// Compile a Lift program (top-level expression)
    pub fn compile_program(
        &mut self,
        expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<FuncId, String> {
        // PREPROCESSING STEP: Collect named functions and anonymous lambdas
        // first (we need their bodies to do capture analysis BEFORE compiling).
        let mut function_defs = Vec::new();
        self.collect_function_definitions(expr, &mut function_defs);

        let mut anon: Vec<(String, Expr, usize)> = Vec::new();
        {
            let mut tmp: Vec<(String, &Expr, usize)> = Vec::new();
            let mut counter = 0usize;
            self.collect_anonymous_lambdas(expr, &mut tmp, &mut counter);
            for (name, lam, env) in tmp {
                anon.push((name, lam.clone(), env));
            }
        }
        for (name, _, env) in &anon {
            self.anonymous_lambdas.insert(*env, name.clone());
        }

        // CAPTURE ANALYSIS: compute the closure environment for every
        // function (named + anonymous) before any of them are compiled, so
        // each function's signature already knows which extra hidden
        // parameters it needs and every call site can pass them.
        //
        // Pass 1: direct captures.
        let mut all_captures: HashMap<String, Vec<String>> = HashMap::new();
        for (fn_name, lambda_expr) in &function_defs {
            if let Expr::Lambda { value: func, .. } = lambda_expr {
                all_captures.insert(
                    fn_name.to_string(),
                    Self::find_direct_captured_variables(func),
                );
            }
        }
        for (name, lam, _env) in &anon {
            if let Expr::Lambda { value: func, .. } = lam {
                all_captures.insert(name.clone(), Self::find_direct_captured_variables(func));
            }
        }
        // Pass 2: iterate to fixed point for transitive captures.
        loop {
            let mut changed = false;
            // Update named functions
            for (fn_name, lambda_expr) in &function_defs {
                if let Expr::Lambda { value: func, .. } = lambda_expr {
                    let new_caps =
                        Self::find_captured_variables_with_transitive(func, &all_captures);
                    let old = all_captures.get(*fn_name).cloned().unwrap_or_default();
                    if new_caps.len() != old.len() || !new_caps.iter().all(|c| old.contains(c)) {
                        all_captures.insert(fn_name.to_string(), new_caps);
                        changed = true;
                    }
                }
            }
            for (name, lam, _env) in &anon {
                if let Expr::Lambda { value: func, .. } = lam {
                    let new_caps =
                        Self::find_captured_variables_with_transitive(func, &all_captures);
                    let old = all_captures.get(name).cloned().unwrap_or_default();
                    if new_caps.len() != old.len() || !new_caps.iter().all(|c| old.contains(c)) {
                        all_captures.insert(name.clone(), new_caps);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        // Resolve types for each capture by looking up each name from the
        // FUNCTION'S OWN environment scope (so reachability walks up the
        // right chain). Functions defined inside a nested block can capture
        // that block's locals, which aren't visible from scope 0.
        let mut env_for_fn: HashMap<String, usize> = HashMap::new();
        for (fn_name, lambda_expr) in &function_defs {
            if let Expr::Lambda { environment, .. } = lambda_expr {
                env_for_fn.insert(fn_name.to_string(), *environment);
            }
        }
        for (name, lam, env) in &anon {
            let _ = lam; // env is the authoritative scope id
            env_for_fn.insert(name.clone(), *env);
        }

        self.function_captures = all_captures
            .into_iter()
            .filter_map(|(name, caps)| {
                if caps.is_empty() {
                    return None;
                }
                // Search from the function's own scope so captures defined in
                // any enclosing scope (including non-program-level blocks)
                // resolve correctly.
                let lookup_scope = env_for_fn.get(&name).copied().unwrap_or(0);
                let typed: Vec<(String, DataType)> = caps
                    .into_iter()
                    .filter_map(|var_name| {
                        let idx = symbols.find_index_reachable_from(&var_name, lookup_scope)?;
                        let ty = symbols.get_symbol_type(&idx)?;
                        Some((var_name, ty))
                    })
                    .collect();
                Some((name, typed))
            })
            .collect();

        // Two-phase function processing. First DECLARE every function (named
        // and anonymous) so each one's FuncId is known, then compile bodies.
        // This lets a named function's body reference any anonymous lambda
        // and vice versa, regardless of source-order or kind.
        // Anonymous lambdas additionally get a per-lambda THUNK that is
        // invoked through the closure ABI by indirect calls (see
        // compile_indirect_call). The thunk loads captures from the closure
        // record and forwards to the body.
        for (fn_name, lambda_expr) in &function_defs {
            self.declare_user_function(fn_name, lambda_expr, symbols)?;
        }
        for (name, lam, _env) in &anon {
            self.declare_user_function(name, lam, symbols)?;
            self.declare_lambda_thunk(name, lam, symbols)?;
        }
        for (fn_name, lambda_expr) in function_defs {
            self.compile_user_function(fn_name, lambda_expr, symbols)?;
        }
        for (name, lam, _env) in &anon {
            self.compile_user_function(name, lam, symbols)?;
            self.compile_lambda_thunk(name, lam, symbols)?;
        }

        // Create a main function with signature: () -> i64
        self.ctx
            .func
            .signature
            .returns
            .push(AbiParam::new(types::I64));

        // Create the function in the module
        let func_id = self
            .module
            .declare_function(
                "main",
                cranelift_module::Linkage::Export,
                &self.ctx.func.signature,
            )
            .map_err(|e| format!("Failed to declare main function: {}", e))?;

        // Build the function body
        {
            let mut builder = FunctionBuilder::new(&mut self.ctx.func, &mut self.builder_context);

            // Create entry block
            let entry_block = builder.create_block();
            builder.append_block_params_for_function_params(entry_block);
            builder.switch_to_block(entry_block);
            builder.seal_block(entry_block);

            // Declare runtime functions in this function's scope
            let mut runtime_refs = HashMap::new();
            for (name, func_id) in &self.runtime_funcs {
                let func_ref = self
                    .module
                    .declare_func_in_func(*func_id, &mut builder.func);
                runtime_refs.insert(name.clone(), func_ref);
            }

            // Declare user functions in this function's scope
            let mut user_func_refs = HashMap::new();
            for (name, func_id) in &self.function_refs {
                let func_ref = self
                    .module
                    .declare_func_in_func(*func_id, &mut builder.func);
                user_func_refs.insert(name.clone(), func_ref);
            }

            // Pre-allocate stack slots for heap-typed `let` bindings so that
            // re-execution inside loops releases the previous value. Same
            // reason as in compile_user_function. See pre_allocate_heap_let_slots.
            let pointer_type = self.module.target_config().pointer_type();
            Self::pre_allocate_heap_let_slots(
                &mut builder,
                expr,
                symbols,
                &mut self.variables,
                pointer_type,
            );

            // Compile the program expression with user function support
            let result = Self::compile_expr_static(
                &mut builder,
                expr,
                symbols,
                &runtime_refs,
                &user_func_refs,
                &self.function_captures,
                &mut self.variables,
            )?;

            // Release all owned heap variables before returning
            Self::emit_scope_releases(
                &mut builder,
                &self.variables,
                &runtime_refs,
                None, // Main doesn't skip any variable
            )?;

            // Return the result (or 0 if Unit)
            let return_value = result.unwrap_or_else(|| builder.ins().iconst(types::I64, 0));
            builder.ins().return_(&[return_value]);

            // Finalize the function
            builder.finalize();
        }

        // Define the function in the module
        self.module
            .define_function(func_id, &mut self.ctx)
            .map_err(|e| format!("Failed to define main function: {}", e))?;

        // Clear the context for future compilations
        self.module.clear_context(&mut self.ctx);

        Ok(func_id)
    }

    /// Main expression compiler - dispatches to specialized compile methods
    pub(super) fn compile_expr_static(
        builder: &mut FunctionBuilder,
        expr: &Expr,
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        match expr {
            // Literals
            Expr::Literal { value: lit, .. } => {
                Self::compile_literal_with_runtime(builder, lit, runtime_funcs)
            }
            Expr::RuntimeData(lit) => {
                Self::compile_literal_with_runtime(builder, lit, runtime_funcs)
            }

            // Binary operations
            Expr::BinaryExpr {
                left, op, right, ..
            } => Self::compile_binary_expr(
                builder,
                left,
                op,
                right,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Unary operations
            Expr::UnaryExpr {
                op, expr: inner, ..
            } => Self::compile_unary_expr(
                builder,
                op,
                inner,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Output
            Expr::Output { data, .. } => {
                Self::compile_output(
                    builder,
                    data,
                    symbols,
                    runtime_funcs,
                    user_func_refs,
                    function_captures,
                    variables,
                )?;
                Ok(None) // output returns Unit
            }

            // Program and Block
            Expr::Program { body, .. } => Self::compile_block_body(
                builder,
                body,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),
            Expr::Block { body, .. } => Self::compile_block_body(
                builder,
                body,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Control flow
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => Self::compile_if_expr(
                builder,
                cond,
                then,
                final_else,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::While { cond, body, .. } => Self::compile_while_expr(
                builder,
                cond,
                body,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Variables
            Expr::Let {
                var_name,
                value,
                data_type,
                ..
            } => Self::compile_let(
                builder,
                var_name,
                value,
                data_type,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::Variable { name, .. } => Self::compile_variable(builder, name, variables),

            Expr::Assign { name, value, .. } => Self::compile_assign(
                builder,
                name,
                value,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Collections
            Expr::ListLiteral {
                data_type, data, ..
            } => Self::compile_list_literal(
                builder,
                data_type,
                data,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::MapLiteral {
                key_type,
                value_type,
                data,
                ..
            } => Self::compile_map_literal(
                builder,
                key_type,
                value_type,
                data,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::Index { expr, index, .. } => Self::compile_index(
                builder,
                expr,
                index,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Built-in functions
            Expr::Len { expr, .. } => Self::compile_len(
                builder,
                expr,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::MethodCall {
                receiver,
                method_name,
                args,
                ..
            } => Self::compile_method_call(
                builder,
                receiver,
                method_name,
                args,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Range
            Expr::Range { start, end, .. } => {
                Self::compile_range(builder, start, end, runtime_funcs)
            }

            // Structs
            Expr::StructLiteral {
                type_name, fields, ..
            } => Self::compile_struct_literal(
                builder,
                type_name,
                fields,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::FieldAccess {
                expr, field_name, ..
            } => Self::compile_field_access(
                builder,
                expr,
                field_name,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            Expr::FieldAssign {
                expr,
                field_name,
                value,
                ..
            } => Self::compile_field_assign(
                builder,
                expr,
                field_name,
                value,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Unit
            Expr::Unit => Ok(None),

            // Function calls
            Expr::Call {
                fn_name,
                args,
                index,
                ..
            } => Self::compile_function_call(
                builder,
                fn_name,
                args,
                index,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            ),

            // Function definitions (handled in preprocessing, so return Unit here)
            Expr::DefineFunction { .. } => Ok(None),

            // Type definitions (compile-time only, return Unit)
            Expr::DefineType { .. } => Ok(None),

            // A bare Lambda used as a value (passed as an argument, stored in
            // a let, etc.). Materialize a refcounted closure record whose
            // `fn_ptr` field is the address of the lambda's thunk and whose
            // `captures` array holds the current values of every variable the
            // lambda referenced from an enclosing scope. Indirect calls
            // (compile_indirect_call) load fn_ptr from the closure and pass
            // the closure pointer as a hidden first argument; the thunk
            // unpacks captures and forwards to the body.
            Expr::Lambda { environment, .. } => {
                let body_name = format!("__lambda_env{}", environment);
                let thunk_name = format!("{}__thunk", body_name);
                let thunk_ref = user_func_refs.get(&thunk_name).ok_or_else(|| {
                    format!(
                        "Anonymous lambda thunk not registered (expected name {})",
                        thunk_name
                    )
                })?;
                let thunk_addr = builder.ins().func_addr(types::I64, *thunk_ref);

                let captures: Vec<(String, DataType)> = function_captures
                    .get(&body_name)
                    .cloned()
                    .unwrap_or_default();
                let n_caps = builder.ins().iconst(types::I64, captures.len() as i64);

                // Allocate the closure (refcount=1).
                let new_ref = runtime_funcs
                    .get("lift_closure_new")
                    .ok_or("lift_closure_new not declared")?;
                let call = builder.ins().call(*new_ref, &[thunk_addr, n_caps]);
                let closure_ptr = builder.inst_results(call)[0];

                // Set each capture. Heap captures are retained inside
                // lift_closure_set_capture, so the closure now owns one
                // reference per heap capture.
                let set_ref = runtime_funcs
                    .get("lift_closure_set_capture")
                    .ok_or("lift_closure_set_capture not declared")?;
                for (i, (cap_name, cap_type)) in captures.iter().enumerate() {
                    let var_info = variables.get(cap_name).ok_or_else(|| {
                        format!(
                            "Capture '{}' for lambda {} not visible at materialization site",
                            cap_name, body_name
                        )
                    })?;
                    let raw = builder
                        .ins()
                        .stack_load(var_info.cranelift_type, var_info.slot, 0);
                    // The set_capture runtime takes captures as i64; bitcast
                    // f64 floats to fit.
                    let resolved = Self::resolve_type_alias(cap_type, symbols);
                    let val = if matches!(resolved, DataType::Flt) {
                        builder.ins().bitcast(types::I64, MemFlags::new(), raw)
                    } else {
                        raw
                    };
                    let idx = builder.ins().iconst(types::I64, i as i64);
                    let tag = super::types::data_type_to_type_tag(&resolved);
                    let tag_val = builder.ins().iconst(types::I8, tag as i64);
                    builder
                        .ins()
                        .call(*set_ref, &[closure_ptr, idx, val, tag_val]);
                }

                Ok(Some(closure_ptr))
            }

            _ => Err(format!("Compilation not yet implemented for: {:?}", expr)),
        }
    }

    /// Returns true if the expression produces an owned heap value that the consumer
    /// is responsible for releasing. Variable loads are borrowed (tracked by the variable).
    /// Index and FieldAccess return retained values from runtime (retain-on-borrow).
    /// Everything else that produces a heap type creates a fresh owned allocation.
    pub(super) fn is_owned_temporary(expr: &Expr) -> bool {
        // Only Variable expressions are borrowed from tracked variables.
        // Index, FieldAccess, MethodCall, Call, etc. all return owned values.
        !matches!(expr, Expr::Variable { .. })
    }

    /// Resolve type aliases to their underlying types (re-exported from types module)
    pub(super) fn resolve_type_alias(data_type: &DataType, symbols: &SymbolTable) -> DataType {
        resolve_type_alias(data_type, symbols)
    }

    /// Convert Lift DataType to Cranelift Type (re-exported from types module)
    pub(super) fn data_type_to_cranelift_type(dt: &DataType, pointer_type: Type) -> Type {
        super::types::data_type_to_cranelift_type(dt, pointer_type)
    }

    /// Emit a retain call for a heap-typed value
    pub(super) fn emit_retain(
        builder: &mut FunctionBuilder,
        val: Value,
        lift_type: &DataType,
        runtime_funcs: &HashMap<String, FuncRef>,
    ) -> Result<(), String> {
        let func_name = match lift_type {
            DataType::Str => "lift_str_retain",
            DataType::List { .. } => "lift_list_retain",
            DataType::Map { .. } => "lift_map_retain",
            DataType::Range(_) => "lift_range_retain",
            DataType::Struct(_) => "lift_struct_retain",
            DataType::Fn { .. } => "lift_closure_retain",
            _ => return Ok(()), // Not a heap type
        };
        if let Some(func_ref) = runtime_funcs.get(func_name) {
            builder.ins().call(*func_ref, &[val]);
        }
        Ok(())
    }

    /// Emit a release call for a heap-typed value
    pub(super) fn emit_release(
        builder: &mut FunctionBuilder,
        val: Value,
        lift_type: &DataType,
        runtime_funcs: &HashMap<String, FuncRef>,
    ) -> Result<(), String> {
        let func_name = match lift_type {
            DataType::Str => "lift_str_release",
            DataType::List { .. } => "lift_list_release",
            DataType::Map { .. } => "lift_map_release",
            DataType::Range(_) => "lift_range_release",
            DataType::Struct(_) => "lift_struct_release",
            DataType::Fn { .. } => "lift_closure_release",
            _ => return Ok(()), // Not a heap type
        };
        if let Some(func_ref) = runtime_funcs.get(func_name) {
            builder.ins().call(*func_ref, &[val]);
        }
        Ok(())
    }

    /// Emit release calls for all owned heap variables at scope exit.
    /// `skip_var` is the variable whose value is being returned (don't release it).
    pub(super) fn emit_scope_releases(
        builder: &mut FunctionBuilder,
        variables: &HashMap<String, VarInfo>,
        runtime_funcs: &HashMap<String, FuncRef>,
        skip_var: Option<&str>,
    ) -> Result<(), String> {
        use crate::compile_types::is_heap_type;

        for (name, var_info) in variables {
            if var_info.is_param {
                continue; // Don't release function parameters
            }
            if let Some(skip) = skip_var {
                if name == skip {
                    continue; // Don't release the return value
                }
            }
            if let Some(ref lt) = var_info.lift_type {
                if is_heap_type(lt) {
                    let val = builder
                        .ins()
                        .stack_load(var_info.cranelift_type, var_info.slot, 0);
                    Self::emit_release(builder, val, lt, runtime_funcs)?;
                }
            }
        }
        Ok(())
    }

    /// Find the name of the variable being returned (last expression in body).
    pub(super) fn find_return_variable(expr: &Expr) -> Option<String> {
        match expr {
            Expr::Block { body, .. } | Expr::Program { body, .. } => {
                body.iter().rev().find_map(|e| {
                    if matches!(
                        e,
                        Expr::Unit | Expr::DefineFunction { .. } | Expr::DefineType { .. }
                    ) {
                        None
                    } else {
                        Self::find_return_variable(e)
                    }
                })
            }
            Expr::Variable { name, .. } => Some(name.clone()),
            _ => None,
        }
    }
}
