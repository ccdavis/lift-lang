// Expression compilation methods for Cranelift code generation

use super::types::VarInfo;
use super::CodeGenerator;
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, LiteralData, Operator};
use cranelift::prelude::*;
use cranelift_codegen::ir::FuncRef;
use cranelift_module::Module;
use std::collections::HashMap;

impl<'a, M: Module> CodeGenerator<'a, M> {
    pub(super) fn compile_literal(
        builder: &mut FunctionBuilder,
        lit: &LiteralData,
    ) -> Result<Option<Value>, String> {
        match lit {
            LiteralData::Int(i) => {
                let val = builder.ins().iconst(types::I64, *i);
                Ok(Some(val))
            }
            LiteralData::Flt(f) => {
                let val = builder.ins().f64const(*f);
                Ok(Some(val))
            }
            LiteralData::Bool(b) => {
                let val = builder.ins().iconst(types::I64, if *b { 1 } else { 0 });
                Ok(Some(val))
            }
            LiteralData::Str(_s) => {
                // String literals need access to runtime functions
                // For now, we'll return an error and handle them in compile_literal_with_runtime
                Err("String literals require runtime function access - use compile_literal_with_runtime".to_string())
            }
        }
    }

    pub(super) fn compile_literal_with_runtime(
        builder: &mut FunctionBuilder,
        lit: &LiteralData,
        runtime_funcs: &HashMap<String, FuncRef>,
    ) -> Result<Option<Value>, String> {
        match lit {
            LiteralData::Str(s) => {
                // Create a stack slot big enough for the string + null terminator
                let byte_len = s.len() + 1; // +1 for null terminator
                let slot =
                    builder.create_sized_stack_slot(cranelift_codegen::ir::StackSlotData::new(
                        cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
                        byte_len as u32,
                        0,
                    ));

                // Store each byte of the string in the stack slot
                for (i, byte) in s.bytes().enumerate() {
                    let byte_val = builder.ins().iconst(types::I8, byte as i64);
                    builder.ins().stack_store(byte_val, slot, i as i32);
                }
                // Store null terminator
                let null_byte = builder.ins().iconst(types::I8, 0);
                builder.ins().stack_store(null_byte, slot, s.len() as i32);

                // Get pointer to the stack slot
                let str_ptr = builder.ins().stack_addr(types::I64, slot, 0);

                // Call lift_str_literal to get an immortal pooled string
                // (deduplicated, no refcount overhead)
                let func_ref = runtime_funcs
                    .get("lift_str_literal")
                    .ok_or_else(|| "Runtime function lift_str_literal not found".to_string())?;
                let inst = builder.ins().call(*func_ref, &[str_ptr]);
                let result = builder.inst_results(inst)[0];

                Ok(Some(result))
            }
            // For non-string literals, use the simpler version
            _ => Self::compile_literal(builder, lit),
        }
    }

    pub(super) fn compile_binary_expr(
        builder: &mut FunctionBuilder,
        left: &Expr,
        op: &Operator,
        right: &Expr,
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        use crate::semantic::determine_type_with_symbols;
        use crate::syntax::DataType;

        // Check the type of the left operand to determine operation type
        // We must check the original left (before any reordering) to get the correct type
        let left_type_raw = determine_type_with_symbols(left, symbols, 0);
        let left_type = left_type_raw.map(|t| Self::resolve_type_alias(&t, symbols));

        // Also check right operand type for better type inference
        let right_type_raw = determine_type_with_symbols(right, symbols, 0);
        let right_type = right_type_raw.map(|t| Self::resolve_type_alias(&t, symbols));

        // Determine if this is a string or float operation
        let is_string_op =
            matches!(left_type, Some(DataType::Str)) || matches!(right_type, Some(DataType::Str));
        let is_float_op =
            matches!(left_type, Some(DataType::Flt)) || matches!(right_type, Some(DataType::Flt));

        if is_string_op {
            let left_val = Self::compile_expr_static(
                builder,
                left,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("String operation requires non-Unit left operand")?;
            let right_val = Self::compile_expr_static(
                builder,
                right,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("String operation requires non-Unit right operand")?;

            match op {
                Operator::Add => {
                    // String concatenation
                    let func_ref = runtime_funcs
                        .get("lift_str_concat")
                        .ok_or_else(|| "Runtime function lift_str_concat not found".to_string())?;
                    let inst = builder.ins().call(*func_ref, &[left_val, right_val]);
                    let result = builder.inst_results(inst)[0];
                    // Release temporary string operands (concat borrows, creates new result)
                    if Self::is_owned_temporary(left) {
                        Self::emit_release(builder, left_val, &DataType::Str, runtime_funcs)?;
                    }
                    if Self::is_owned_temporary(right) {
                        Self::emit_release(builder, right_val, &DataType::Str, runtime_funcs)?;
                    }
                    return Ok(Some(result));
                }
                Operator::Eq => {
                    // String equality
                    let func_ref = runtime_funcs
                        .get("lift_str_eq")
                        .ok_or_else(|| "Runtime function lift_str_eq not found".to_string())?;
                    let inst = builder.ins().call(*func_ref, &[left_val, right_val]);
                    let result_i8 = builder.inst_results(inst)[0];
                    // Extend I8 to I64
                    let result_i64 = builder.ins().uextend(types::I64, result_i8);
                    // Release temporary string operands
                    if Self::is_owned_temporary(left) {
                        Self::emit_release(builder, left_val, &DataType::Str, runtime_funcs)?;
                    }
                    if Self::is_owned_temporary(right) {
                        Self::emit_release(builder, right_val, &DataType::Str, runtime_funcs)?;
                    }
                    return Ok(Some(result_i64));
                }
                Operator::Neq => {
                    // String inequality (not equal)
                    let func_ref = runtime_funcs
                        .get("lift_str_eq")
                        .ok_or_else(|| "Runtime function lift_str_eq not found".to_string())?;
                    let inst = builder.ins().call(*func_ref, &[left_val, right_val]);
                    let result_i8 = builder.inst_results(inst)[0];
                    // Extend I8 to I64
                    let eq_i64 = builder.ins().uextend(types::I64, result_i8);
                    // Negate with XOR 1 (0 becomes 1, 1 becomes 0)
                    let one = builder.ins().iconst(types::I64, 1);
                    let neq = builder.ins().bxor(eq_i64, one);
                    // Release temporary string operands
                    if Self::is_owned_temporary(left) {
                        Self::emit_release(builder, left_val, &DataType::Str, runtime_funcs)?;
                    }
                    if Self::is_owned_temporary(right) {
                        Self::emit_release(builder, right_val, &DataType::Str, runtime_funcs)?;
                    }
                    return Ok(Some(neq));
                }
                _ => return Err(format!("Operator {:?} not supported for strings", op)),
            }
        }

        // Handle float operations
        if is_float_op {
            let mut left_val = Self::compile_expr_static(
                builder,
                left,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("Float operation requires non-Unit left operand")?;
            let mut right_val = Self::compile_expr_static(
                builder,
                right,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("Float operation requires non-Unit right operand")?;

            // Promote Int to Flt if necessary
            // If left is Int but right is Flt, convert left to Flt
            if matches!(left_type, Some(DataType::Int)) && matches!(right_type, Some(DataType::Flt))
            {
                left_val = builder.ins().fcvt_from_sint(types::F64, left_val);
            }
            // If right is Int but left is Flt, convert right to Flt
            if matches!(right_type, Some(DataType::Int)) && matches!(left_type, Some(DataType::Flt))
            {
                right_val = builder.ins().fcvt_from_sint(types::F64, right_val);
            }

            let result = match op {
                Operator::Add => builder.ins().fadd(left_val, right_val),
                Operator::Sub => builder.ins().fsub(left_val, right_val),
                Operator::Mul => builder.ins().fmul(left_val, right_val),
                Operator::Div => builder.ins().fdiv(left_val, right_val),
                Operator::Gt => {
                    let cmp = builder
                        .ins()
                        .fcmp(FloatCC::GreaterThan, left_val, right_val);
                    builder.ins().uextend(types::I64, cmp)
                }
                Operator::Lt => {
                    let cmp = builder.ins().fcmp(FloatCC::LessThan, left_val, right_val);
                    builder.ins().uextend(types::I64, cmp)
                }
                Operator::Gte => {
                    let cmp = builder
                        .ins()
                        .fcmp(FloatCC::GreaterThanOrEqual, left_val, right_val);
                    builder.ins().uextend(types::I64, cmp)
                }
                Operator::Lte => {
                    let cmp = builder
                        .ins()
                        .fcmp(FloatCC::LessThanOrEqual, left_val, right_val);
                    builder.ins().uextend(types::I64, cmp)
                }
                Operator::Eq => {
                    let cmp = builder.ins().fcmp(FloatCC::Equal, left_val, right_val);
                    builder.ins().uextend(types::I64, cmp)
                }
                Operator::Neq => {
                    let cmp = builder.ins().fcmp(FloatCC::NotEqual, left_val, right_val);
                    builder.ins().uextend(types::I64, cmp)
                }
                _ => return Err(format!("Operator {:?} not yet implemented for floats", op)),
            };
            return Ok(Some(result));
        }

        // Handle struct comparison (only Eq and Neq supported)
        let is_struct_op = matches!(left_type, Some(DataType::Struct(_)))
            || matches!(right_type, Some(DataType::Struct(_)));
        if is_struct_op && matches!(op, Operator::Eq | Operator::Neq) {
            let left_val = Self::compile_expr_static(
                builder,
                left,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("Struct comparison requires non-Unit left operand")?;
            let right_val = Self::compile_expr_static(
                builder,
                right,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("Struct comparison requires non-Unit right operand")?;

            match op {
                Operator::Eq => {
                    // Struct equality
                    let func_ref = runtime_funcs
                        .get("lift_struct_eq")
                        .ok_or_else(|| "Runtime function lift_struct_eq not found".to_string())?;
                    let inst = builder.ins().call(*func_ref, &[left_val, right_val]);
                    let result_i8 = builder.inst_results(inst)[0];
                    // Extend I8 to I64
                    let result_i64 = builder.ins().uextend(types::I64, result_i8);
                    return Ok(Some(result_i64));
                }
                Operator::Neq => {
                    // Struct inequality (not equal)
                    let func_ref = runtime_funcs
                        .get("lift_struct_eq")
                        .ok_or_else(|| "Runtime function lift_struct_eq not found".to_string())?;
                    let inst = builder.ins().call(*func_ref, &[left_val, right_val]);
                    let result_i8 = builder.inst_results(inst)[0];
                    // Extend I8 to I64
                    let eq_i64 = builder.ins().uextend(types::I64, result_i8);
                    // Negate with XOR 1 (0 becomes 1, 1 becomes 0)
                    let one = builder.ins().iconst(types::I64, 1);
                    let neq = builder.ins().bxor(eq_i64, one);
                    return Ok(Some(neq));
                }
                _ => return Err(format!("Operator {:?} not supported for structs", op)),
            }
        }

        // Handle Range operator
        if matches!(op, Operator::Range) {
            let left_val = Self::compile_expr_static(
                builder,
                left,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("Range operation requires non-Unit left operand")?;
            let right_val = Self::compile_expr_static(
                builder,
                right,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or("Range operation requires non-Unit right operand")?;

            // Call lift_range_new(start, end)
            let func_ref = runtime_funcs
                .get("lift_range_new")
                .ok_or_else(|| "Runtime function lift_range_new not found".to_string())?;
            let inst = builder.ins().call(*func_ref, &[left_val, right_val]);
            let range_ptr = builder.inst_results(inst)[0];
            return Ok(Some(range_ptr));
        }

        // For integer operations, compile operands and perform integer operations
        let left_val = Self::compile_expr_static(
            builder,
            left,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?
        .ok_or("Binary operation requires non-Unit left operand")?;
        let right_val = Self::compile_expr_static(
            builder,
            right,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?
        .ok_or("Binary operation requires non-Unit right operand")?;

        let result = match op {
            Operator::Add => builder.ins().iadd(left_val, right_val),
            Operator::Sub => builder.ins().isub(left_val, right_val),
            Operator::Mul => builder.ins().imul(left_val, right_val),
            Operator::Div => builder.ins().sdiv(left_val, right_val),
            Operator::Gt => {
                let cmp = builder
                    .ins()
                    .icmp(IntCC::SignedGreaterThan, left_val, right_val);
                builder.ins().uextend(types::I64, cmp)
            }
            Operator::Lt => {
                let cmp = builder
                    .ins()
                    .icmp(IntCC::SignedLessThan, left_val, right_val);
                builder.ins().uextend(types::I64, cmp)
            }
            Operator::Gte => {
                let cmp = builder
                    .ins()
                    .icmp(IntCC::SignedGreaterThanOrEqual, left_val, right_val);
                builder.ins().uextend(types::I64, cmp)
            }
            Operator::Lte => {
                let cmp = builder
                    .ins()
                    .icmp(IntCC::SignedLessThanOrEqual, left_val, right_val);
                builder.ins().uextend(types::I64, cmp)
            }
            Operator::Eq => {
                let cmp = builder.ins().icmp(IntCC::Equal, left_val, right_val);
                builder.ins().uextend(types::I64, cmp)
            }
            Operator::Neq => {
                let cmp = builder.ins().icmp(IntCC::NotEqual, left_val, right_val);
                builder.ins().uextend(types::I64, cmp)
            }
            Operator::And => {
                // Logical AND: both operands must be non-zero
                // Convert each operand to boolean (0 or 1), then AND them
                let zero = builder.ins().iconst(types::I64, 0);
                let left_bool = builder.ins().icmp(IntCC::NotEqual, left_val, zero);
                let right_bool = builder.ins().icmp(IntCC::NotEqual, right_val, zero);
                let result_bool = builder.ins().band(left_bool, right_bool);
                builder.ins().uextend(types::I64, result_bool)
            }
            Operator::Or => {
                // Logical OR: at least one operand must be non-zero
                // Convert each operand to boolean (0 or 1), then OR them
                let zero = builder.ins().iconst(types::I64, 0);
                let left_bool = builder.ins().icmp(IntCC::NotEqual, left_val, zero);
                let right_bool = builder.ins().icmp(IntCC::NotEqual, right_val, zero);
                let result_bool = builder.ins().bor(left_bool, right_bool);
                builder.ins().uextend(types::I64, result_bool)
            }
            _ => return Err(format!("Operator {:?} not yet implemented", op)),
        };

        Ok(Some(result))
    }

    pub(super) fn compile_unary_expr(
        builder: &mut FunctionBuilder,
        op: &Operator,
        expr: &Expr,
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        let val = Self::compile_expr_static(
            builder,
            expr,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?
        .ok_or("Unary operation requires non-Unit operand")?;

        let result = match op {
            Operator::Sub => {
                // Negate: 0 - val
                let zero = builder.ins().iconst(types::I64, 0);
                builder.ins().isub(zero, val)
            }
            Operator::Not => {
                // Boolean not: val == 0
                let zero = builder.ins().iconst(types::I64, 0);
                let cmp = builder.ins().icmp(IntCC::Equal, val, zero);
                builder.ins().uextend(types::I64, cmp)
            }
            _ => return Err(format!("Unary operator {:?} not yet implemented", op)),
        };

        Ok(Some(result))
    }

    pub(super) fn compile_block_body(
        builder: &mut FunctionBuilder,
        body: &[Expr],
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        use crate::compile_types::is_heap_type;
        use crate::semantic::determine_type_with_symbols;

        let mut last_value = None;
        let body_len = body.len();

        for (i, expr) in body.iter().enumerate() {
            last_value = Self::compile_expr_static(
                builder,
                expr,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?;

            // Release discarded heap temporaries from non-last expressions
            if i < body_len - 1 {
                if let Some(val) = last_value {
                    if Self::is_owned_temporary(expr) {
                        if let Some(expr_type) = determine_type_with_symbols(expr, symbols, 0) {
                            let resolved = Self::resolve_type_alias(&expr_type, symbols);
                            if is_heap_type(&resolved) {
                                Self::emit_release(builder, val, &resolved, runtime_funcs)?;
                            }
                        }
                    }
                }
            }
        }

        Ok(last_value)
    }

    pub(super) fn compile_if_expr(
        builder: &mut FunctionBuilder,
        cond: &Expr,
        then_expr: &Expr,
        else_expr: &Expr,
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        // Evaluate the condition
        let cond_val = Self::compile_expr_static(
            builder,
            cond,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?
        .ok_or("If condition must produce a value")?;

        // Create blocks for the then branch, else branch, and merge point
        let then_block = builder.create_block();
        let else_block = builder.create_block();
        let merge_block = builder.create_block();

        // Check if this if expression produces a value
        let produces_value = !matches!(then_expr, Expr::Unit) || !matches!(else_expr, Expr::Unit);

        // Create a stack slot to store the result if needed
        let result_slot = if produces_value {
            Some(builder.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                8, // 8 bytes covers I64, F64, and pointers
                0,
            )))
        } else {
            None
        };

        // Branch based on condition
        // In Cranelift, brif branches if value is non-zero
        builder
            .ins()
            .brif(cond_val, then_block, &[], else_block, &[]);

        // Snapshot the variable set so we can identify variables introduced in
        // each branch. Without this, variables declared inside a branch leak
        // into the outer variables map and emit_scope_releases at function exit
        // will load from a stack slot that may be uninitialized (if the other
        // branch ran), then call lift_*_release on garbage → SIGSEGV.
        // See block_scoped_release below.
        let pre_branch_vars: std::collections::HashSet<String> =
            variables.keys().cloned().collect();

        // ----- Then branch -----
        builder.switch_to_block(then_block);
        builder.seal_block(then_block);
        let then_val = Self::compile_expr_static(
            builder,
            then_expr,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?;

        // Track the actual value type (I64, F64, etc.) so the load matches the stores.
        // Both branches must agree (typechecker enforces this); we capture from the first
        // branch that produces a value.
        let mut result_type: Option<types::Type> = None;

        if produces_value {
            let then_result = then_val.unwrap_or_else(|| builder.ins().iconst(types::I64, 0));
            result_type = Some(builder.func.dfg.value_type(then_result));
            builder
                .ins()
                .stack_store(then_result, result_slot.unwrap(), 0);
        }
        Self::block_scoped_release(
            builder,
            variables,
            &pre_branch_vars,
            then_expr,
            runtime_funcs,
        )?;
        builder.ins().jump(merge_block, &[]);

        // ----- Else branch -----
        builder.switch_to_block(else_block);
        builder.seal_block(else_block);
        let else_val = Self::compile_expr_static(
            builder,
            else_expr,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?;

        if produces_value {
            let else_result = else_val.unwrap_or_else(|| builder.ins().iconst(types::I64, 0));
            if result_type.is_none() {
                result_type = Some(builder.func.dfg.value_type(else_result));
            }
            builder
                .ins()
                .stack_store(else_result, result_slot.unwrap(), 0);
        }
        Self::block_scoped_release(
            builder,
            variables,
            &pre_branch_vars,
            else_expr,
            runtime_funcs,
        )?;
        builder.ins().jump(merge_block, &[]);

        // Switch to merge block and load the result
        builder.switch_to_block(merge_block);
        builder.seal_block(merge_block);

        if produces_value {
            let load_type = result_type.unwrap_or(types::I64);
            let result = builder
                .ins()
                .stack_load(load_type, result_slot.unwrap(), 0);
            // Variables introduced in either branch were owned by that branch
            // and have already been released (or returned). Drop their entries
            // from the map so the outer scope's release pass doesn't touch
            // their (now possibly stale) slots.
            variables.retain(|name, _| pre_branch_vars.contains(name));
            Ok(Some(result))
        } else {
            variables.retain(|name, _| pre_branch_vars.contains(name));
            Ok(None)
        }
    }

    /// Release heap variables introduced in a branch before its merge jump.
    ///
    /// `pre_branch_vars` is the snapshot of variable names that existed before
    /// the branch ran. Any variables added during the branch are owned by the
    /// branch's scope and must be released at branch exit — except the one
    /// being returned as the branch's value, if any.
    fn block_scoped_release(
        builder: &mut FunctionBuilder,
        variables: &HashMap<String, VarInfo>,
        pre_branch_vars: &std::collections::HashSet<String>,
        branch_expr: &Expr,
        runtime_funcs: &HashMap<String, FuncRef>,
    ) -> Result<(), String> {
        use crate::compile_types::is_heap_type;

        let returned_var = Self::find_return_variable(branch_expr);
        for (name, var_info) in variables {
            if pre_branch_vars.contains(name) {
                continue;
            }
            if var_info.is_param {
                continue;
            }
            if returned_var.as_deref() == Some(name.as_str()) {
                continue;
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

    pub(super) fn compile_while_expr(
        builder: &mut FunctionBuilder,
        cond: &Expr,
        body: &Expr,
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<Option<Value>, String> {
        // Create blocks for loop header, body, and exit
        let loop_header = builder.create_block();
        let loop_body = builder.create_block();
        let loop_exit = builder.create_block();

        // Jump to the loop header
        builder.ins().jump(loop_header, &[]);

        // Loop header: evaluate condition and branch
        builder.switch_to_block(loop_header);
        let cond_val = Self::compile_expr_static(
            builder,
            cond,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?
        .ok_or("While condition must produce a value")?;

        builder.ins().brif(cond_val, loop_body, &[], loop_exit, &[]);

        // Loop body: execute body and jump back to header
        builder.switch_to_block(loop_body);
        Self::compile_expr_static(
            builder,
            body,
            symbols,
            runtime_funcs,
            user_func_refs,

            function_captures,
            variables,
        )?;
        builder.ins().jump(loop_header, &[]);
        builder.seal_block(loop_body);

        // loop_header has two predecessors: the initial jump (line 630) and the
        // back-edge from loop_body (just emitted). Both are now declared, so it
        // is safe to seal. Sealing earlier causes Cranelift's SSA builder to
        // panic when the back-edge tries to declare a new predecessor.
        builder.seal_block(loop_header);

        // Exit block
        builder.switch_to_block(loop_exit);
        builder.seal_block(loop_exit);

        // While loops return Unit
        Ok(None)
    }

    pub(super) fn compile_output(
        builder: &mut FunctionBuilder,
        data: &[Expr],
        symbols: &SymbolTable,
        runtime_funcs: &HashMap<String, FuncRef>,
        user_func_refs: &HashMap<String, FuncRef>,

        function_captures: &HashMap<String, Vec<(String, DataType)>>,
        variables: &mut HashMap<String, VarInfo>,
    ) -> Result<(), String> {
        use crate::compile_types::is_heap_type;
        use crate::semantic::determine_type_with_symbols;
        use crate::syntax::DataType;

        for expr in data {
            // Determine the type of the expression
            let expr_type_raw = determine_type_with_symbols(expr, symbols, 0)
                .ok_or_else(|| format!("Cannot determine type for output expression"))?;

            // Resolve TypeRef to underlying type
            let expr_type = Self::resolve_type_alias(&expr_type_raw, symbols);

            // Compile the expression to get the value
            let val = Self::compile_expr_static(
                builder,
                expr,
                symbols,
                runtime_funcs,
                user_func_refs,

                function_captures,
                variables,
            )?
            .ok_or_else(|| "Output requires non-Unit expression".to_string())?;

            // Determine which output function to call based on type
            let (func_name, needs_conversion) = match expr_type {
                DataType::Int => ("lift_output_int", false),
                DataType::Flt => ("lift_output_float", false),
                DataType::Bool => ("lift_output_bool", true), // Need to convert I64 to I8
                DataType::Str => ("lift_output_str", false),
                DataType::Range(_) => ("lift_output_range", false),
                DataType::List { .. } => ("lift_output_list", false),
                DataType::Map { .. } => ("lift_output_map", false),
                DataType::Struct(_) => ("lift_output_struct", false),
                _ => {
                    return Err(format!(
                        "Output not yet supported for type: {:?}",
                        expr_type
                    ))
                }
            };

            // Get the function reference
            let func_ref = runtime_funcs
                .get(func_name)
                .ok_or_else(|| format!("Runtime function not found: {}", func_name))?;

            // Convert value if needed
            let call_val = if needs_conversion {
                builder.ins().ireduce(types::I8, val)
            } else {
                val
            };

            // Call the function
            builder.ins().call(*func_ref, &[call_val]);

            // Release temporary heap values after output (output borrows, doesn't own)
            if is_heap_type(&expr_type) && Self::is_owned_temporary(expr) {
                Self::emit_release(builder, val, &expr_type, runtime_funcs)?;
            }
        }

        // Print newline after all output items (to match interpreter behavior)
        let newline_func = runtime_funcs
            .get("lift_output_newline")
            .ok_or_else(|| "Runtime function not found: lift_output_newline".to_string())?;
        builder.ins().call(*newline_func, &[]);

        Ok(())
    }

    pub(super) fn compile_range(
        builder: &mut FunctionBuilder,
        start: &LiteralData,
        end: &LiteralData,
        runtime_funcs: &HashMap<String, FuncRef>,
    ) -> Result<Option<Value>, String> {
        // Extract integer values from start and end
        let start_val = match start {
            LiteralData::Int(i) => builder.ins().iconst(types::I64, *i),
            _ => return Err("Range start must be an integer".to_string()),
        };

        let end_val = match end {
            LiteralData::Int(i) => builder.ins().iconst(types::I64, *i),
            _ => return Err("Range end must be an integer".to_string()),
        };

        // Call lift_range_new(start, end) to create the range
        let func_ref = runtime_funcs
            .get("lift_range_new")
            .ok_or_else(|| "Runtime function lift_range_new not found".to_string())?;
        let inst = builder.ins().call(*func_ref, &[start_val, end_val]);
        let range_ptr = builder.inst_results(inst)[0];

        Ok(Some(range_ptr))
    }
}
