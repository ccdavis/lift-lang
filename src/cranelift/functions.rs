// Function compilation methods for Cranelift code generation

use super::types::VarInfo;
use super::CodeGenerator;
use crate::compile_types::is_heap_type;
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, Function};
use cranelift::prelude::*;
use cranelift_codegen::ir::{FuncRef, Type};
use cranelift_module::Module;
use std::collections::{HashMap, HashSet};

impl<'a, M: Module> CodeGenerator<'a, M> {
    // ----- Capture (free variable) analysis ----------------------------------
    // A function "captures" a variable if it references the variable but doesn't
    // declare it locally and it isn't one of the function's parameters. We
    // close over captures at compile time by appending each capture as a
    // hidden parameter to the function's signature, and by passing the
    // capture's current value at every call site. Transitive captures
    // (function A calls B, B captures X → A also needs X) are computed by
    // iterating to a fixed point.

    /// Walk an expression tree and record every name read as a Variable.
    fn collect_variable_refs(expr: &Expr, vars: &mut HashSet<String>) {
        match expr {
            Expr::Variable { name, .. } => {
                vars.insert(name.clone());
            }
            Expr::Program { body, .. } | Expr::Block { body, .. } => {
                for e in body {
                    Self::collect_variable_refs(e, vars);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                Self::collect_variable_refs(cond, vars);
                Self::collect_variable_refs(then, vars);
                Self::collect_variable_refs(final_else, vars);
            }
            Expr::While { cond, body, .. } => {
                Self::collect_variable_refs(cond, vars);
                Self::collect_variable_refs(body, vars);
            }
            Expr::Let { value, .. } | Expr::Assign { value, .. } => {
                Self::collect_variable_refs(value, vars);
            }
            Expr::BinaryExpr { left, right, .. } => {
                Self::collect_variable_refs(left, vars);
                Self::collect_variable_refs(right, vars);
            }
            Expr::UnaryExpr { expr, .. } => {
                Self::collect_variable_refs(expr, vars);
            }
            Expr::Call { args, .. } => {
                for a in args {
                    Self::collect_variable_refs(&a.value, vars);
                }
            }
            Expr::MethodCall { receiver, args, .. } => {
                Self::collect_variable_refs(receiver, vars);
                for a in args {
                    Self::collect_variable_refs(&a.value, vars);
                }
            }
            Expr::Output { data, .. } => {
                for e in data {
                    Self::collect_variable_refs(e, vars);
                }
            }
            Expr::Len { expr, .. } => Self::collect_variable_refs(expr, vars),
            Expr::Index { expr, index, .. } => {
                Self::collect_variable_refs(expr, vars);
                Self::collect_variable_refs(index, vars);
            }
            Expr::ListLiteral { data, .. } => {
                for e in data {
                    Self::collect_variable_refs(e, vars);
                }
            }
            Expr::MapLiteral { data, .. } => {
                for (_k, v) in data {
                    Self::collect_variable_refs(v, vars);
                }
            }
            Expr::StructLiteral { fields, .. } => {
                for (_n, v) in fields {
                    Self::collect_variable_refs(v, vars);
                }
            }
            Expr::FieldAccess { expr, .. } => Self::collect_variable_refs(expr, vars),
            Expr::FieldAssign { expr, value, .. } => {
                Self::collect_variable_refs(expr, vars);
                Self::collect_variable_refs(value, vars);
            }
            _ => {} // Literals, RuntimeData, Lambda body (handled separately), etc.
        }
    }

    /// Names that are *introduced* in this body via `let`. Anything outside
    /// these (and outside the function's own parameters) is a candidate
    /// capture. Note: this descends into if/while bodies but NOT into nested
    /// Lambda/DefineFunction (those are separate scopes).
    fn collect_local_declarations(expr: &Expr, locals: &mut HashSet<String>) {
        match expr {
            Expr::Let {
                var_name, value, ..
            } => {
                locals.insert(var_name.clone());
                Self::collect_local_declarations(value, locals);
            }
            Expr::Program { body, .. } | Expr::Block { body, .. } => {
                for e in body {
                    Self::collect_local_declarations(e, locals);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                Self::collect_local_declarations(cond, locals);
                Self::collect_local_declarations(then, locals);
                Self::collect_local_declarations(final_else, locals);
            }
            Expr::While { cond, body, .. } => {
                Self::collect_local_declarations(cond, locals);
                Self::collect_local_declarations(body, locals);
            }
            _ => {}
        }
    }

    /// Names of every function called inside this body. Used to propagate
    /// transitive captures: if I call B and B captures X, I also need X.
    fn collect_function_calls(expr: &Expr, calls: &mut HashSet<String>) {
        match expr {
            Expr::Call { fn_name, args, .. } => {
                calls.insert(fn_name.clone());
                for a in args {
                    Self::collect_function_calls(&a.value, calls);
                }
            }
            Expr::Program { body, .. } | Expr::Block { body, .. } => {
                for e in body {
                    Self::collect_function_calls(e, calls);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                Self::collect_function_calls(cond, calls);
                Self::collect_function_calls(then, calls);
                Self::collect_function_calls(final_else, calls);
            }
            Expr::While { cond, body, .. } => {
                Self::collect_function_calls(cond, calls);
                Self::collect_function_calls(body, calls);
            }
            Expr::Let { value, .. } | Expr::Assign { value, .. } => {
                Self::collect_function_calls(value, calls);
            }
            Expr::BinaryExpr { left, right, .. } => {
                Self::collect_function_calls(left, calls);
                Self::collect_function_calls(right, calls);
            }
            Expr::UnaryExpr { expr, .. } => Self::collect_function_calls(expr, calls),
            Expr::MethodCall { receiver, args, .. } => {
                Self::collect_function_calls(receiver, calls);
                for a in args {
                    Self::collect_function_calls(&a.value, calls);
                }
            }
            Expr::Output { data, .. } => {
                for e in data {
                    Self::collect_function_calls(e, calls);
                }
            }
            Expr::Len { expr, .. } => Self::collect_function_calls(expr, calls),
            Expr::Index { expr, index, .. } => {
                Self::collect_function_calls(expr, calls);
                Self::collect_function_calls(index, calls);
            }
            Expr::ListLiteral { data, .. } => {
                for e in data {
                    Self::collect_function_calls(e, calls);
                }
            }
            Expr::MapLiteral { data, .. } => {
                for (_k, v) in data {
                    Self::collect_function_calls(v, calls);
                }
            }
            Expr::StructLiteral { fields, .. } => {
                for (_n, v) in fields {
                    Self::collect_function_calls(v, calls);
                }
            }
            Expr::FieldAccess { expr, .. } => Self::collect_function_calls(expr, calls),
            Expr::FieldAssign { expr, value, .. } => {
                Self::collect_function_calls(expr, calls);
                Self::collect_function_calls(value, calls);
            }
            _ => {}
        }
    }

    /// Variables this function references but neither declares nor takes as a
    /// parameter — its DIRECT captures.
    pub(super) fn find_direct_captured_variables(function: &Function) -> Vec<String> {
        let mut referenced = HashSet::new();
        Self::collect_variable_refs(&function.body, &mut referenced);

        let params: HashSet<String> = function.params.iter().map(|p| p.name.clone()).collect();
        let mut locals = HashSet::new();
        Self::collect_local_declarations(&function.body, &mut locals);

        referenced
            .into_iter()
            .filter(|v| !params.contains(v) && !locals.contains(v))
            .collect()
    }

    /// Direct captures plus everything called functions need that we haven't
    /// already provided locally.
    pub(super) fn find_captured_variables_with_transitive(
        function: &Function,
        all_captures: &HashMap<String, Vec<String>>,
    ) -> Vec<String> {
        let mut captures: HashSet<String> = Self::find_direct_captured_variables(function)
            .into_iter()
            .collect();

        let params: HashSet<String> = function.params.iter().map(|p| p.name.clone()).collect();
        let mut locals = HashSet::new();
        Self::collect_local_declarations(&function.body, &mut locals);

        let mut calls = HashSet::new();
        Self::collect_function_calls(&function.body, &mut calls);

        for callee in &calls {
            if let Some(callee_caps) = all_captures.get(callee) {
                for cap in callee_caps {
                    if !params.contains(cap) && !locals.contains(cap) {
                        captures.insert(cap.clone());
                    }
                }
            }
        }

        captures.into_iter().collect()
    }

    /// Collect all function definitions from an expression tree
    pub(super) fn collect_function_definitions<'e>(
        &self,
        expr: &'e Expr,
        functions: &mut Vec<(&'e str, &'e Expr)>,
    ) {
        match expr {
            Expr::DefineFunction { fn_name, value, .. } => {
                functions.push((fn_name, value));
            }
            Expr::Program { body, .. } | Expr::Block { body, .. } => {
                for e in body {
                    self.collect_function_definitions(e, functions);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                self.collect_function_definitions(cond, functions);
                self.collect_function_definitions(then, functions);
                self.collect_function_definitions(final_else, functions);
            }
            Expr::While { cond, body, .. } => {
                self.collect_function_definitions(cond, functions);
                self.collect_function_definitions(body, functions);
            }
            Expr::Let { value, .. } => {
                self.collect_function_definitions(value, functions);
            }
            Expr::Assign { value, .. } => {
                self.collect_function_definitions(value, functions);
            }
            _ => {} // Other expressions don't contain function definitions
        }
    }

    /// Walk the AST and collect every *anonymous* lambda — a Lambda
    /// expression that isn't the immediate value of a `DefineFunction`. Each
    /// gets a generated name (`__lambda_0`, `__lambda_1`, …); the caller
    /// compiles them as ordinary functions and uses the assigned name to
    /// look up the function pointer when the Lambda is used as a value.
    pub(super) fn collect_anonymous_lambdas<'e>(
        &self,
        expr: &'e Expr,
        lambdas: &mut Vec<(String, &'e Expr, usize)>,
        counter: &mut usize,
    ) {
        match expr {
            Expr::Lambda { environment, .. } => {
                // Name by environment ID (unique per lambda) so use sites can
                // derive the function name from `Expr::Lambda { environment }`
                // without an extra map. Counter kept only for ordering stability.
                let _ = *counter;
                *counter += 1;
                let name = format!("__lambda_env{}", *environment);
                lambdas.push((name, expr, *environment));
            }
            // Skip the lambda that's the immediate value of a named function;
            // those are collected by collect_function_definitions. Still
            // recurse into the body to find lambdas nested inside.
            Expr::DefineFunction { value, .. } => {
                if let Expr::Lambda { value: func, .. } = value.as_ref() {
                    self.collect_anonymous_lambdas(&func.body, lambdas, counter);
                }
            }
            Expr::Program { body, .. } | Expr::Block { body, .. } => {
                for e in body {
                    self.collect_anonymous_lambdas(e, lambdas, counter);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                self.collect_anonymous_lambdas(cond, lambdas, counter);
                self.collect_anonymous_lambdas(then, lambdas, counter);
                self.collect_anonymous_lambdas(final_else, lambdas, counter);
            }
            Expr::While { cond, body, .. } => {
                self.collect_anonymous_lambdas(cond, lambdas, counter);
                self.collect_anonymous_lambdas(body, lambdas, counter);
            }
            Expr::Let { value, .. } => {
                self.collect_anonymous_lambdas(value, lambdas, counter);
            }
            Expr::Assign { value, .. } => {
                self.collect_anonymous_lambdas(value, lambdas, counter);
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    self.collect_anonymous_lambdas(&arg.value, lambdas, counter);
                }
            }
            Expr::MethodCall { receiver, args, .. } => {
                self.collect_anonymous_lambdas(receiver, lambdas, counter);
                for arg in args {
                    self.collect_anonymous_lambdas(&arg.value, lambdas, counter);
                }
            }
            Expr::BinaryExpr { left, right, .. } => {
                self.collect_anonymous_lambdas(left, lambdas, counter);
                self.collect_anonymous_lambdas(right, lambdas, counter);
            }
            Expr::UnaryExpr { expr, .. } => {
                self.collect_anonymous_lambdas(expr, lambdas, counter);
            }
            Expr::ListLiteral { data, .. } => {
                for e in data {
                    self.collect_anonymous_lambdas(e, lambdas, counter);
                }
            }
            Expr::Index { expr, index, .. } => {
                self.collect_anonymous_lambdas(expr, lambdas, counter);
                self.collect_anonymous_lambdas(index, lambdas, counter);
            }
            Expr::StructLiteral { fields, .. } => {
                for (_, value) in fields {
                    self.collect_anonymous_lambdas(value, lambdas, counter);
                }
            }
            Expr::FieldAccess { expr, .. } => {
                self.collect_anonymous_lambdas(expr, lambdas, counter);
            }
            Expr::FieldAssign { expr, value, .. } => {
                self.collect_anonymous_lambdas(expr, lambdas, counter);
                self.collect_anonymous_lambdas(value, lambdas, counter);
            }
            Expr::Output { data, .. } => {
                for e in data {
                    self.collect_anonymous_lambdas(e, lambdas, counter);
                }
            }
            Expr::Len { expr, .. } => {
                self.collect_anonymous_lambdas(expr, lambdas, counter);
            }
            _ => {} // Literals, variables, etc. don't contain lambdas
        }
    }

    /// Walk the function body, find every heap-typed `let` binding, allocate
    /// its stack slot in the entry block, zero-initialize it, and pre-register
    /// it in `variables`.
    ///
    /// Why: in straight-line code compile_let's "new variable" path skips the
    /// release-old step. That's fine the first time the let runs, but inside a
    /// while/recursion-driven loop the let's IR runs many times and each
    /// repeat overwrites the slot without releasing the previous heap value —
    /// every iteration's allocation leaks. Pre-allocating and zero-initing
    /// forces compile_let into its rebind path, which does load-release-store
    /// and (because the slot starts at NULL) safely no-ops on the very first
    /// iteration.
    ///
    /// Detecting "is this let in a loop?" without analyzing control flow would
    /// duplicate scope tracking we don't have, so we just promote *every*
    /// heap let. The cost is a single i64 store at function entry per heap
    /// let — negligible.
    pub(super) fn pre_allocate_heap_let_slots(
        builder: &mut FunctionBuilder,
        body: &Expr,
        symbols: &SymbolTable,
        variables: &mut HashMap<String, VarInfo>,
        pointer_type: Type,
    ) {
        Self::collect_heap_lets(body, symbols, variables, builder, pointer_type);
    }

    fn collect_heap_lets(
        expr: &Expr,
        symbols: &SymbolTable,
        variables: &mut HashMap<String, VarInfo>,
        builder: &mut FunctionBuilder,
        pointer_type: Type,
    ) {
        match expr {
            Expr::Let {
                var_name,
                data_type,
                value,
                ..
            } => {
                // Recurse into the value first (in case it contains nested lets,
                // e.g. `let outer = if cond { let inner = [...]; inner } ...`).
                Self::collect_heap_lets(value, symbols, variables, builder, pointer_type);

                // Determine the declared/inferred type. If we can't, skip — the
                // main compile_let path will deal with it (or error).
                let raw_type = if !matches!(data_type, DataType::Unsolved) {
                    data_type.clone()
                } else if let Some(t) =
                    crate::semantic::determine_type_with_symbols(value, symbols, 0)
                {
                    t
                } else {
                    return;
                };
                let lift_type = Self::resolve_type_alias(&raw_type, symbols);

                if !is_heap_type(&lift_type) {
                    return;
                }

                // Don't shadow an existing entry (e.g. if we already pre-allocated
                // this name from an earlier sibling branch). The first one wins
                // and compile_let will hit the rebind path either way.
                if variables.contains_key(var_name) {
                    return;
                }

                let cranelift_type = Self::data_type_to_cranelift_type(&lift_type, pointer_type);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    8,
                    0,
                ));
                // Zero-init so the very first release sees a NULL pointer (no-op).
                let zero = builder.ins().iconst(types::I64, 0);
                builder.ins().stack_store(zero, slot, 0);

                variables.insert(
                    var_name.clone(),
                    VarInfo {
                        slot,
                        cranelift_type,
                        lift_type: Some(lift_type),
                        is_param: false,
                    },
                );
            }
            Expr::Block { body, .. } | Expr::Program { body, .. } => {
                for e in body {
                    Self::collect_heap_lets(e, symbols, variables, builder, pointer_type);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                Self::collect_heap_lets(cond, symbols, variables, builder, pointer_type);
                Self::collect_heap_lets(then, symbols, variables, builder, pointer_type);
                Self::collect_heap_lets(final_else, symbols, variables, builder, pointer_type);
            }
            Expr::While { cond, body, .. } => {
                Self::collect_heap_lets(cond, symbols, variables, builder, pointer_type);
                Self::collect_heap_lets(body, symbols, variables, builder, pointer_type);
            }
            Expr::Assign { value, .. } => {
                Self::collect_heap_lets(value, symbols, variables, builder, pointer_type);
            }
            _ => {}
        }
    }

    /// Declare a user function in the module: build its signature (including
    /// hidden capture params), call `declare_function`, and remember both the
    /// FuncId and the Signature on `self`. Idempotent — calling twice is a
    /// no-op once the function is registered. This MUST run for every named
    /// function and every anonymous lambda before any body is compiled, so
    /// bodies can reference each other regardless of compile order.
    pub(super) fn declare_user_function(
        &mut self,
        fn_name: &str,
        lambda_expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<(), String> {
        if self.function_refs.contains_key(fn_name) {
            return Ok(());
        }

        let function = match lambda_expr {
            Expr::Lambda { value, .. } => value,
            _ => {
                return Err(format!(
                    "DefineFunction value must be a Lambda, got: {:?}",
                    lambda_expr
                ))
            }
        };

        let mut sig = self.module.make_signature();
        let pointer_type = self.module.target_config().pointer_type();

        for param in &function.params {
            let resolved_param_type = Self::resolve_type_alias(&param.data_type, symbols);
            let param_type = Self::data_type_to_cranelift_type(&resolved_param_type, pointer_type);
            sig.params.push(AbiParam::new(param_type));
        }

        // Append captured variables as HIDDEN parameters at the end of the
        // signature. They're invisible at the source level — every call site
        // passes the values from the caller's scope (see append_capture_args).
        let captures: Vec<(String, DataType)> = self
            .function_captures
            .get(fn_name)
            .cloned()
            .unwrap_or_default();
        for (_cap_name, cap_type) in &captures {
            let resolved = Self::resolve_type_alias(cap_type, symbols);
            sig.params
                .push(AbiParam::new(Self::data_type_to_cranelift_type(
                    &resolved,
                    pointer_type,
                )));
        }

        let resolved_return_type = Self::resolve_type_alias(&function.return_type, symbols);
        let return_type = Self::data_type_to_cranelift_type(&resolved_return_type, pointer_type);
        sig.returns.push(AbiParam::new(return_type));

        let func_id = self
            .module
            .declare_function(fn_name, cranelift_module::Linkage::Local, &sig)
            .map_err(|e| format!("Failed to declare function {}: {}", fn_name, e))?;

        self.function_refs.insert(fn_name.to_string(), func_id);
        self.function_sigs.insert(fn_name.to_string(), sig);

        Ok(())
    }

    /// Compile a user-defined function body. Requires `declare_user_function`
    /// to have already registered the function so its FuncId and Signature
    /// are available in `self.function_refs` / `self.function_sigs`.
    pub(super) fn compile_user_function(
        &mut self,
        fn_name: &str,
        lambda_expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<(), String> {
        // Idempotent declare — covers callers that haven't done a separate
        // declare pass.
        self.declare_user_function(fn_name, lambda_expr, symbols)?;

        let function = match lambda_expr {
            Expr::Lambda { value, .. } => value,
            _ => {
                return Err(format!(
                    "DefineFunction value must be a Lambda, got: {:?}",
                    lambda_expr
                ))
            }
        };

        let pointer_type = self.module.target_config().pointer_type();
        let captures: Vec<(String, DataType)> = self
            .function_captures
            .get(fn_name)
            .cloned()
            .unwrap_or_default();

        let func_id = *self.function_refs.get(fn_name).expect("declared above");
        let sig = self
            .function_sigs
            .get(fn_name)
            .cloned()
            .expect("declared above");

        // Create a new context for this function
        let mut func_ctx = self.module.make_context();
        func_ctx.func.signature = sig;

        // Build the function body
        {
            let mut builder = FunctionBuilder::new(&mut func_ctx.func, &mut self.builder_context);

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

            // Declare other user functions in this scope (for recursion and mutual recursion)
            let mut user_func_refs = HashMap::new();
            for (name, func_id) in &self.function_refs {
                let func_ref = self
                    .module
                    .declare_func_in_func(*func_id, &mut builder.func);
                user_func_refs.insert(name.clone(), func_ref);
            }

            // Get function parameters as Cranelift values
            let block_params = builder.block_params(entry_block).to_vec();

            // Create variables for parameters
            let mut variables = HashMap::new();
            for (i, param) in function.params.iter().enumerate() {
                let param_value = block_params[i];
                // Resolve TypeRef to underlying type
                let resolved_param_type = Self::resolve_type_alias(&param.data_type, symbols);
                let param_type =
                    Self::data_type_to_cranelift_type(&resolved_param_type, pointer_type);

                {
                    let slot = builder.create_sized_stack_slot(StackSlotData::new(
                        StackSlotKind::ExplicitSlot,
                        8,
                        0,
                    ));
                    builder.ins().stack_store(param_value, slot, 0);
                    variables.insert(
                        param.name.clone(),
                        VarInfo {
                            slot,
                            cranelift_type: param_type,
                            lift_type: Some(resolved_param_type.clone()),
                            is_param: true, // Parameters are not owned by this function
                        },
                    );
                }
            }

            // Register hidden capture parameters as ordinary variables in the
            // local scope. They live in stack slots like any other parameter
            // so subsequent variable lookups resolve them transparently. The
            // body code sees `max_iter` (or whatever the capture is named)
            // exactly as if it had been declared in scope.
            let n_regular = function.params.len();
            for (i, (cap_name, cap_type)) in captures.iter().enumerate() {
                let block_idx = n_regular + i;
                let cap_value = block_params[block_idx];
                let resolved_cap_type = Self::resolve_type_alias(cap_type, symbols);
                let cl_type = Self::data_type_to_cranelift_type(&resolved_cap_type, pointer_type);
                let slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    8,
                    0,
                ));
                builder.ins().stack_store(cap_value, slot, 0);
                variables.insert(
                    cap_name.clone(),
                    VarInfo {
                        slot,
                        cranelift_type: cl_type,
                        lift_type: Some(resolved_cap_type),
                        is_param: true, // Don't release at function exit
                    },
                );
            }

            // Pre-allocate stack slots for every heap-typed `let` binding in the
            // body and zero-initialize them. This ensures that when the let is
            // re-executed (e.g. inside a while loop), compile_let hits the
            // rebind path — load → release → store — and the first iteration's
            // release sees NULL (a no-op for all our heap release functions),
            // not uninitialized garbage. Without this, every iteration's
            // previous heap value leaked, since let-in-loop emits its IR once
            // but runs N times.
            Self::pre_allocate_heap_let_slots(
                &mut builder,
                &function.body,
                symbols,
                &mut variables,
                pointer_type,
            );

            // Compile function body
            let result = Self::compile_expr_static(
                &mut builder,
                &function.body,
                symbols,
                &runtime_refs,
                &user_func_refs,
                &self.function_captures,
                &mut variables,
            )?;

            // Handle return value - all functions must return a value
            let return_value =
                result.ok_or_else(|| format!("Function '{}' must return a value", fn_name))?;

            // Release all owned heap variables before returning (skip the return variable)
            let return_var = Self::find_return_variable(&function.body);
            Self::emit_scope_releases(
                &mut builder,
                &variables,
                &runtime_refs,
                return_var.as_deref(),
            )?;

            builder.ins().return_(&[return_value]);

            // Finalize
            builder.finalize();
        }

        // DEBUG: Print the Cranelift IR for this function
        if std::env::var("LIFT_DEBUG_IR").is_ok() {
            eprintln!("=== Cranelift IR for function {} ===", fn_name);
            eprintln!("{}", func_ctx.func.display());
        }

        // Define the function in the module
        self.module
            .define_function(func_id, &mut func_ctx)
            .map_err(|e| {
                eprintln!("Cranelift IR that failed verification:");
                eprintln!("{}", func_ctx.func.display());
                format!("Failed to define function {}: {}", fn_name, e)
            })?;

        // Clear context
        self.module.clear_context(&mut func_ctx);

        Ok(())
    }

    /// Declare the per-lambda thunk used by indirect calls. The thunk has
    /// signature `(closure*, visible_params...) -> ret`, matching the
    /// `Fn(...): R` source type one-for-one regardless of how many things
    /// the lambda actually captured. Without thunks, each lambda's body has
    /// hidden capture params appended, which would force every indirect-call
    /// site to know the (otherwise opaque) capture count + types.
    pub(super) fn declare_lambda_thunk(
        &mut self,
        body_name: &str,
        lambda_expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<(), String> {
        let thunk_name = format!("{}__thunk", body_name);
        if self.function_refs.contains_key(&thunk_name) {
            return Ok(());
        }
        let function = match lambda_expr {
            Expr::Lambda { value, .. } => value,
            _ => {
                return Err(format!(
                    "declare_lambda_thunk on non-Lambda: {:?}",
                    lambda_expr
                ))
            }
        };
        let pointer_type = self.module.target_config().pointer_type();
        let mut sig = self.module.make_signature();
        // Hidden first param: closure pointer.
        sig.params.push(AbiParam::new(pointer_type));
        // Visible params (matching the Fn source type).
        for param in &function.params {
            let resolved = Self::resolve_type_alias(&param.data_type, symbols);
            sig.params
                .push(AbiParam::new(Self::data_type_to_cranelift_type(
                    &resolved,
                    pointer_type,
                )));
        }
        let resolved_ret = Self::resolve_type_alias(&function.return_type, symbols);
        sig.returns
            .push(AbiParam::new(Self::data_type_to_cranelift_type(
                &resolved_ret,
                pointer_type,
            )));
        let func_id = self
            .module
            .declare_function(&thunk_name, cranelift_module::Linkage::Local, &sig)
            .map_err(|e| format!("Failed to declare thunk {}: {}", thunk_name, e))?;
        self.function_refs.insert(thunk_name.clone(), func_id);
        self.function_sigs.insert(thunk_name, sig);
        Ok(())
    }

    /// Compile the body of a lambda thunk. Loads each capture from the
    /// closure record, then calls the underlying lambda body with the
    /// visible args followed by the capture values, and returns the body's
    /// result.
    pub(super) fn compile_lambda_thunk(
        &mut self,
        body_name: &str,
        lambda_expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<(), String> {
        let thunk_name = format!("{}__thunk", body_name);
        let function = match lambda_expr {
            Expr::Lambda { value, .. } => value,
            _ => {
                return Err(format!(
                    "compile_lambda_thunk on non-Lambda: {:?}",
                    lambda_expr
                ))
            }
        };
        let captures: Vec<(String, DataType)> = self
            .function_captures
            .get(body_name)
            .cloned()
            .unwrap_or_default();

        let body_func_id = *self
            .function_refs
            .get(body_name)
            .ok_or_else(|| format!("Lambda body {} not declared", body_name))?;
        let thunk_func_id = *self
            .function_refs
            .get(&thunk_name)
            .ok_or_else(|| format!("Lambda thunk {} not declared", thunk_name))?;
        let thunk_sig = self
            .function_sigs
            .get(&thunk_name)
            .cloned()
            .ok_or_else(|| format!("Lambda thunk {} sig missing", thunk_name))?;

        let mut func_ctx = self.module.make_context();
        func_ctx.func.signature = thunk_sig;

        {
            let mut builder = FunctionBuilder::new(&mut func_ctx.func, &mut self.builder_context);
            let entry = builder.create_block();
            builder.append_block_params_for_function_params(entry);
            builder.switch_to_block(entry);
            builder.seal_block(entry);

            // Import the body function so we can call it.
            let body_ref = self
                .module
                .declare_func_in_func(body_func_id, &mut builder.func);

            // Import lift_closure_get_capture for capture loads.
            let get_cap_id = *self
                .runtime_funcs
                .get("lift_closure_get_capture")
                .ok_or("lift_closure_get_capture not declared")?;
            let get_cap_ref = self
                .module
                .declare_func_in_func(get_cap_id, &mut builder.func);

            let block_params = builder.block_params(entry).to_vec();
            let closure_ptr = block_params[0];
            // Visible args follow the closure pointer.
            let n_visible = function.params.len();
            let mut body_args: Vec<Value> = Vec::with_capacity(n_visible + captures.len());
            for i in 0..n_visible {
                body_args.push(block_params[1 + i]);
            }
            // Load each capture; bitcast i64→f64 if the capture is Flt.
            for (i, (_cap_name, cap_type)) in captures.iter().enumerate() {
                let idx = builder.ins().iconst(types::I64, i as i64);
                let call = builder.ins().call(get_cap_ref, &[closure_ptr, idx]);
                let raw = builder.inst_results(call)[0];
                let resolved = Self::resolve_type_alias(cap_type, symbols);
                let val = if matches!(resolved, DataType::Flt) {
                    builder.ins().bitcast(types::F64, MemFlags::new(), raw)
                } else {
                    raw
                };
                body_args.push(val);
            }

            let call = builder.ins().call(body_ref, &body_args);
            let body_result = builder.inst_results(call).to_vec();
            if body_result.is_empty() {
                builder.ins().return_(&[]);
            } else {
                builder.ins().return_(&body_result);
            }
            builder.finalize();
        }

        if std::env::var("LIFT_DEBUG_IR").is_ok() {
            eprintln!("=== Cranelift IR for thunk {} ===", thunk_name);
            eprintln!("{}", func_ctx.func.display());
        }
        self.module
            .define_function(thunk_func_id, &mut func_ctx)
            .map_err(|e| {
                eprintln!("Cranelift IR that failed verification:");
                eprintln!("{}", func_ctx.func.display());
                format!("Failed to define thunk {}: {}", thunk_name, e)
            })?;
        self.module.clear_context(&mut func_ctx);
        Ok(())
    }

    /// Indirect function call: load a function pointer from a variable
    /// (typically a Fn-typed parameter) and emit `call_indirect` against a
    /// signature derived from the Fn type. Args bind positionally — Fn
    /// types don't carry parameter names.
    fn compile_indirect_call(
        builder: &mut FunctionBuilder,
        fn_var_name: &str,
        args: &[crate::syntax::KeywordArg],
        param_types: &[DataType],
        return_type: &DataType,
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        if args.len() != param_types.len() {
            return Err(format!(
                "indirect call to {fn_var_name}: expected {} args, got {}",
                param_types.len(),
                args.len()
            ));
        }

        // Load the closure pointer from the variable's stack slot. The
        // variable's value is now a `*mut LiftClosure` (Fn-typed values
        // are heap-allocated closure records that wrap a thunk pointer
        // plus captured-environment values).
        let var_info = variables
            .get(fn_var_name)
            .ok_or_else(|| format!("Indirect call: variable {fn_var_name} not found"))?;
        let closure_ptr = builder
            .ins()
            .stack_load(var_info.cranelift_type, var_info.slot, 0);

        // Load fn_ptr from the closure (via the runtime helper, which also
        // null-guards). The thunk's signature is `(closure*, visible...) -> R`.
        let get_fn_ref = *runtime_funcs
            .get("lift_closure_get_fn")
            .ok_or("lift_closure_get_fn not declared")?;
        let call = builder.ins().call(get_fn_ref, &[closure_ptr]);
        let fn_ptr = builder.inst_results(call)[0];

        // Build the indirect-call signature: (closure*, visible_params...) -> ret.
        // Reuse the calling convention of the enclosing function — same conv
        // is used for every JIT-emitted lambda body and thunk in this module.
        let pointer_type = builder.func.dfg.value_type(closure_ptr);
        let call_conv = builder.func.signature.call_conv;
        let mut sig = cranelift::prelude::Signature::new(call_conv);
        sig.params.push(AbiParam::new(pointer_type));
        for pt in param_types {
            let resolved = Self::resolve_type_alias(pt, symbols);
            sig.params
                .push(AbiParam::new(Self::data_type_to_cranelift_type(
                    &resolved,
                    pointer_type,
                )));
        }
        let resolved_ret = Self::resolve_type_alias(return_type, symbols);
        if !matches!(resolved_ret, DataType::Unit) {
            sig.returns
                .push(AbiParam::new(Self::data_type_to_cranelift_type(
                    &resolved_ret,
                    pointer_type,
                )));
        }
        let sig_ref = builder.import_signature(sig);

        // Compile each argument in declaration order.
        let mut arg_values: Vec<Value> = Vec::with_capacity(1 + args.len());
        arg_values.push(closure_ptr);
        for arg in args {
            let v = Self::compile_expr_static(
                builder,
                &arg.value,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            )?
            .ok_or_else(|| {
                format!("indirect call to {fn_var_name}: argument is Unit (no value)")
            })?;
            arg_values.push(v);
        }

        let call = builder.ins().call_indirect(sig_ref, fn_ptr, &arg_values);

        // Release owned-temp heap args after the indirect call (caller-owned-
        // temp convention). arg_values[0] is the closure pointer (borrowed),
        // visible args are at +1.
        for (i, arg) in args.iter().enumerate() {
            if Self::is_owned_temporary(&arg.value) {
                let pt = &param_types[i];
                let resolved = Self::resolve_type_alias(pt, symbols);
                if crate::compile_types::is_heap_type(&resolved) {
                    Self::emit_release(builder, arg_values[i + 1], &resolved, runtime_funcs)?;
                }
            }
        }

        let results = builder.inst_results(call);
        if results.is_empty() {
            Ok(None)
        } else {
            Ok(Some(results[0]))
        }
    }

    pub(super) fn compile_function_call(
        builder: &mut FunctionBuilder,
        fn_name: &str,
        args: &[crate::syntax::KeywordArg],
        index: &(usize, usize),
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        // Check if this is UFCS (Uniform Function Call Syntax)
        // UFCS calls have first argument named "self"
        if let Some(first_arg) = args.first() {
            if first_arg.name == "self" {
                // This is UFCS - convert to method call
                let remaining_args = &args[1..];
                return Self::compile_method_call(
                    builder,
                    &first_arg.value,
                    fn_name,
                    remaining_args,
                    symbols,
                    runtime_funcs,
                    user_func_refs,
                    function_captures,
                    variables,
                );
            }
        }

        // Indirect call: the symbol is a *variable* of `Fn(...): T` type
        // (typically a parameter holding a lambda's function pointer). We
        // load the pointer, build a Cranelift signature from the Fn type,
        // and emit `call_indirect`. Args are bound positionally — Fn types
        // carry no parameter names. (Declared functions also carry an `Fn`
        // type in the symbol table; those are direct calls, below.)
        if let (
            false,
            Some(DataType::Fn {
                params: fn_params,
                return_type,
            }),
        ) = (
            symbols.is_function(index),
            symbols.get_symbol_type(index),
        ) {
            return Self::compile_indirect_call(
                builder,
                fn_name,
                args,
                &fn_params,
                &return_type,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            );
        }

        // Regular function call - look up the function reference
        let func_ref = user_func_refs
            .get(fn_name)
            .ok_or_else(|| format!("Undefined function: {}", fn_name))?;

        // Get function from symbol table to determine parameter order
        let func_expr = symbols
            .get_symbol_value(index)
            .ok_or_else(|| format!("Function {} not in symbol table", fn_name))?;

        // Extract the Function from DefineFunction -> Lambda or directly from Lambda
        let function = match func_expr {
            Expr::DefineFunction { value, .. } => match value.as_ref() {
                Expr::Lambda { value: f, .. } => f,
                _ => {
                    return Err(format!(
                        "{} DefineFunction does not contain Lambda",
                        fn_name
                    ))
                }
            },
            Expr::Lambda { value: f, .. } => f,
            _ => {
                return Err(format!(
                    "{} is not a function (got: {:?})",
                    fn_name, func_expr
                ))
            }
        };

        // Get parameter names in order
        let param_names = function
            .params
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>();

        // Evaluate arguments in parameter order
        let mut arg_values = Vec::new();
        for param_name in &param_names {
            let arg = args
                .iter()
                .find(|a| &a.name == param_name)
                .ok_or_else(|| format!("Missing argument: {}", param_name))?;

            let val = Self::compile_expr_static(
                builder,
                &arg.value,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            )?
            .ok_or_else(|| format!("Function argument '{}' cannot be Unit", param_name))?;

            arg_values.push(val);
        }

        // Append captured-variable values as hidden args after the regular
        // ones. The callee's signature has these tacked on at the end (see
        // compile_user_function); each capture is looked up in the current
        // scope's `variables` map, which is the caller's scope. If a capture
        // isn't visible here, that means a transitive capture wasn't
        // propagated correctly upstream — error out loudly rather than emit
        // a silently-broken call.
        if let Some(caps) = function_captures.get(fn_name) {
            for (cap_name, _cap_type) in caps {
                let var_info = variables.get(cap_name).ok_or_else(|| {
                    format!(
                        "Capture '{}' for call to '{}' not visible in caller scope",
                        cap_name, fn_name
                    )
                })?;
                let v = builder
                    .ins()
                    .stack_load(var_info.cranelift_type, var_info.slot, 0);
                arg_values.push(v);
            }
        }

        // Call the function
        let inst = builder.ins().call(*func_ref, &arg_values);

        // Release owned-temp heap args after the call. Convention: callee
        // borrows args; caller must release any owned temporaries it produced.
        // Variable args are owned by the caller's scope and stay alive there.
        for (i, param_name) in param_names.iter().enumerate() {
            let arg = args.iter().find(|a| &a.name == param_name).unwrap();
            if Self::is_owned_temporary(&arg.value) {
                if let Some(arg_type) =
                    crate::semantic::determine_type_with_symbols(&arg.value, symbols, 0)
                {
                    let resolved = Self::resolve_type_alias(&arg_type, symbols);
                    if crate::compile_types::is_heap_type(&resolved) {
                        Self::emit_release(builder, arg_values[i], &resolved, runtime_funcs)?;
                    }
                }
            }
        }

        // Get return value (if any)
        let results = builder.inst_results(inst);
        if results.is_empty() {
            Ok(None) // Unit return
        } else {
            Ok(Some(results[0]))
        }
    }

    pub(super) fn compile_method_call(
        builder: &mut FunctionBuilder,
        receiver: &Expr,
        method_name: &str,
        args: &[crate::syntax::KeywordArg],
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        use crate::compile_types::is_heap_type;
        use crate::semantic::determine_type_with_symbols;
        use crate::syntax::{BuiltinMethod, DataType};

        // Determine receiver type
        let receiver_type_raw = determine_type_with_symbols(receiver, symbols, 0)
            .ok_or("Cannot determine receiver type for method call")?;

        // Resolve TypeRef to underlying type
        let receiver_type = Self::resolve_type_alias(&receiver_type_raw, symbols);

        // Get type name for method lookup
        let type_name = match &receiver_type {
            DataType::Str => "Str",
            DataType::List { .. } => "List",
            DataType::Map { .. } => "Map",
            DataType::Int => "Int",
            DataType::Flt => "Flt",
            DataType::Bool => "Bool",
            DataType::Range => "Range",
            DataType::TypeRef(name) => name.as_str(),
            DataType::Struct(def) => def.name.as_str(),
            _ => return Err(format!("No methods for type: {:?}", receiver_type)),
        };

        // Check if this is a built-in method
        let builtin_opt = BuiltinMethod::from_name(type_name, method_name);

        // Compile receiver
        let receiver_val = Self::compile_expr_static(
            builder,
            receiver,
            symbols,
            runtime_funcs,
            user_func_refs,
            function_captures,
            variables,
        )?
        .ok_or("Method receiver cannot be Unit")?;

        // Compile arguments and build argument list (receiver is first arg)
        let mut arg_vals = vec![receiver_val];
        for arg in args {
            let val = Self::compile_expr_static(
                builder,
                &arg.value,
                symbols,
                runtime_funcs,
                user_func_refs,
                function_captures,
                variables,
            )?
            .ok_or_else(|| format!("Method arg '{}' cannot be Unit", arg.name))?;
            arg_vals.push(val);
        }

        // Handle built-in vs user-defined methods
        if let Some(builtin) = builtin_opt {
            // Built-in method - map to runtime function
            let runtime_func_name = match builtin {
                BuiltinMethod::StrUpper => "lift_str_upper",
                BuiltinMethod::StrLower => "lift_str_lower",
                BuiltinMethod::StrSubstring => "lift_str_substring",
                BuiltinMethod::StrContains => "lift_str_contains",
                BuiltinMethod::StrTrim => "lift_str_trim",
                BuiltinMethod::StrSplit => "lift_str_split",
                BuiltinMethod::StrReplace => "lift_str_replace",
                BuiltinMethod::StrStartsWith => "lift_str_starts_with",
                BuiltinMethod::StrEndsWith => "lift_str_ends_with",
                BuiltinMethod::StrIsEmpty => "lift_str_is_empty",

                BuiltinMethod::ListFirst => "lift_list_first",
                BuiltinMethod::ListLast => "lift_list_last",
                BuiltinMethod::ListContains => "lift_list_contains",
                BuiltinMethod::ListSlice => "lift_list_slice",
                BuiltinMethod::ListReverse => "lift_list_reverse",
                BuiltinMethod::ListJoin => "lift_list_join",
                BuiltinMethod::ListIsEmpty => "lift_list_is_empty",

                BuiltinMethod::MapKeys => "lift_map_keys",
                BuiltinMethod::MapValues => "lift_map_values",
                BuiltinMethod::MapContainsKey => "lift_map_contains_key",
                BuiltinMethod::MapIsEmpty => "lift_map_is_empty",
            };

            // Call runtime function
            let func_ref = runtime_funcs
                .get(runtime_func_name)
                .ok_or_else(|| format!("Runtime function not found: {}", runtime_func_name))?;

            let inst = builder.ins().call(*func_ref, &arg_vals);

            // Handle return value (some methods return i8 booleans that need extending to i64)
            let results = builder.inst_results(inst);
            let method_result = if results.is_empty() {
                None
            } else {
                let result = results[0];
                // Convert i8 bool to i64 if needed
                let needs_extension = matches!(
                    builtin,
                    BuiltinMethod::StrContains
                        | BuiltinMethod::StrStartsWith
                        | BuiltinMethod::StrEndsWith
                        | BuiltinMethod::StrIsEmpty
                        | BuiltinMethod::ListContains
                        | BuiltinMethod::ListIsEmpty
                        | BuiltinMethod::MapContainsKey
                        | BuiltinMethod::MapIsEmpty
                );

                if needs_extension {
                    Some(builder.ins().uextend(types::I64, result))
                } else {
                    Some(result)
                }
            };

            // Release temporary receiver for built-in methods (they borrow, don't own)
            if is_heap_type(&receiver_type) && Self::is_owned_temporary(receiver) {
                Self::emit_release(builder, receiver_val, &receiver_type, runtime_funcs)?;
            }

            // Release temporary heap args for built-in methods
            for (i, arg) in args.iter().enumerate() {
                if Self::is_owned_temporary(&arg.value) {
                    if let Some(arg_type) = determine_type_with_symbols(&arg.value, symbols, 0) {
                        let resolved = Self::resolve_type_alias(&arg_type, symbols);
                        if is_heap_type(&resolved) {
                            Self::emit_release(
                                builder,
                                arg_vals[i + 1], // +1 because arg_vals[0] is receiver
                                &resolved,
                                runtime_funcs,
                            )?;
                        }
                    }
                }
            }

            Ok(method_result)
        } else {
            // User-defined method - look it up and call as function
            // Try the original type name first (for methods defined on type aliases)
            let original_type_name = match &receiver_type_raw {
                DataType::TypeRef(name) => Some(name.as_str()),
                _ => None,
            };

            // Build candidate method names: try original type first, then resolved type
            let resolved_method_name = format!("{}.{}", type_name, method_name);
            let func_ref = if let Some(orig_name) = original_type_name {
                let original_method_name = format!("{}.{}", orig_name, method_name);
                // Try original first
                user_func_refs
                    .get(&original_method_name)
                    // Fall back to resolved type
                    .or_else(|| user_func_refs.get(&resolved_method_name))
                    .ok_or_else(|| {
                        format!(
                            "Undefined method: {} (also tried {})",
                            original_method_name, resolved_method_name
                        )
                    })?
            } else {
                // No type alias, just use resolved type name
                user_func_refs
                    .get(&resolved_method_name)
                    .ok_or_else(|| format!("Undefined method: {}", resolved_method_name))?
            };

            let inst = builder.ins().call(*func_ref, &arg_vals);

            // Release owned-temp receiver and heap args (caller-owned-temp
            // convention; user methods borrow their inputs).
            if is_heap_type(&receiver_type) && Self::is_owned_temporary(receiver) {
                Self::emit_release(builder, receiver_val, &receiver_type, runtime_funcs)?;
            }
            for (i, arg) in args.iter().enumerate() {
                if Self::is_owned_temporary(&arg.value) {
                    if let Some(arg_type) = determine_type_with_symbols(&arg.value, symbols, 0) {
                        let resolved = Self::resolve_type_alias(&arg_type, symbols);
                        if is_heap_type(&resolved) {
                            Self::emit_release(builder, arg_vals[i + 1], &resolved, runtime_funcs)?;
                        }
                    }
                }
            }

            let results = builder.inst_results(inst);
            if results.is_empty() {
                Ok(None)
            } else {
                Ok(Some(results[0]))
            }
        }
    }
}
