// JIT Compiler for Lift language using Cranelift

use crate::cranelift::CodeGenerator;
use crate::runtime;
use crate::symboltable::SymbolTable;
use crate::syntax::Expr;
use cranelift_jit::{JITBuilder, JITModule};
use std::error::Error;

pub struct JITCompiler {
    module: JITModule,
}

impl JITCompiler {
    /// Create a new JIT compiler with runtime functions registered
    pub fn new() -> Result<Self, Box<dyn Error>> {
        // Set up the JIT builder
        let mut builder = JITBuilder::new(cranelift_module::default_libcall_names())?;

        // Register runtime functions
        builder.symbol("lift_output_int", runtime::lift_output_int as *const u8);
        builder.symbol("lift_output_float", runtime::lift_output_float as *const u8);
        builder.symbol("lift_output_bool", runtime::lift_output_bool as *const u8);
        builder.symbol("lift_output_str", runtime::lift_output_str as *const u8);
        builder.symbol(
            "lift_output_newline",
            runtime::lift_output_newline as *const u8,
        );
        builder.symbol("lift_output_list", runtime::lift_output_list as *const u8);
        builder.symbol("lift_output_map", runtime::lift_output_map as *const u8);
        builder.symbol("lift_str_new", runtime::lift_str_new as *const u8);
        builder.symbol("lift_str_literal", runtime::lift_str_literal as *const u8);
        builder.symbol("lift_str_concat", runtime::lift_str_concat as *const u8);
        builder.symbol("lift_str_len", runtime::lift_str_len as *const u8);
        builder.symbol("lift_str_eq", runtime::lift_str_eq as *const u8);
        builder.symbol("lift_list_new", runtime::lift_list_new as *const u8);
        builder.symbol("lift_list_set", runtime::lift_list_set as *const u8);
        builder.symbol("lift_list_get", runtime::lift_list_get as *const u8);
        builder.symbol("lift_list_len", runtime::lift_list_len as *const u8);
        builder.symbol("lift_map_new", runtime::lift_map_new as *const u8);
        builder.symbol("lift_map_set", runtime::lift_map_set as *const u8);
        builder.symbol("lift_map_get", runtime::lift_map_get as *const u8);
        builder.symbol("lift_map_len", runtime::lift_map_len as *const u8);
        builder.symbol("lift_range_new", runtime::lift_range_new as *const u8);
        builder.symbol("lift_range_start", runtime::lift_range_start as *const u8);
        builder.symbol("lift_range_end", runtime::lift_range_end as *const u8);
        builder.symbol("lift_output_range", runtime::lift_output_range as *const u8);

        // String method symbols
        builder.symbol("lift_str_upper", runtime::lift_str_upper as *const u8);
        builder.symbol("lift_str_lower", runtime::lift_str_lower as *const u8);
        builder.symbol(
            "lift_str_substring",
            runtime::lift_str_substring as *const u8,
        );
        builder.symbol("lift_str_contains", runtime::lift_str_contains as *const u8);
        builder.symbol("lift_str_trim", runtime::lift_str_trim as *const u8);
        builder.symbol("lift_str_split", runtime::lift_str_split as *const u8);
        builder.symbol("lift_str_replace", runtime::lift_str_replace as *const u8);
        builder.symbol(
            "lift_str_starts_with",
            runtime::lift_str_starts_with as *const u8,
        );
        builder.symbol(
            "lift_str_ends_with",
            runtime::lift_str_ends_with as *const u8,
        );
        builder.symbol("lift_str_is_empty", runtime::lift_str_is_empty as *const u8);

        // List method symbols
        builder.symbol("lift_list_first", runtime::lift_list_first as *const u8);
        builder.symbol("lift_list_last", runtime::lift_list_last as *const u8);
        builder.symbol(
            "lift_list_contains",
            runtime::lift_list_contains as *const u8,
        );
        builder.symbol("lift_list_slice", runtime::lift_list_slice as *const u8);
        builder.symbol("lift_list_reverse", runtime::lift_list_reverse as *const u8);
        builder.symbol("lift_list_join", runtime::lift_list_join as *const u8);
        builder.symbol(
            "lift_list_is_empty",
            runtime::lift_list_is_empty as *const u8,
        );

        // Map method symbols
        builder.symbol("lift_map_keys", runtime::lift_map_keys as *const u8);
        builder.symbol("lift_map_values", runtime::lift_map_values as *const u8);
        builder.symbol(
            "lift_map_contains_key",
            runtime::lift_map_contains_key as *const u8,
        );
        builder.symbol("lift_map_is_empty", runtime::lift_map_is_empty as *const u8);

        // Struct symbols
        builder.symbol("lift_struct_new", runtime::lift_struct_new as *const u8);
        builder.symbol(
            "lift_struct_set_field",
            runtime::lift_struct_set_field as *const u8,
        );
        builder.symbol(
            "lift_struct_get_field",
            runtime::lift_struct_get_field as *const u8,
        );
        builder.symbol(
            "lift_struct_get_field_type",
            runtime::lift_struct_get_field_type as *const u8,
        );
        builder.symbol("lift_struct_eq", runtime::lift_struct_eq as *const u8);
        builder.symbol("lift_list_eq", runtime::lift_list_eq as *const u8);
        builder.symbol("lift_map_eq", runtime::lift_map_eq as *const u8);
        builder.symbol("lift_range_eq", runtime::lift_range_eq as *const u8);
        builder.symbol(
            "lift_output_struct",
            runtime::lift_output_struct as *const u8,
        );
        builder.symbol("lift_struct_free", runtime::lift_struct_free as *const u8);

        // Retain/Release symbols for reference counting
        builder.symbol("lift_str_retain", runtime::lift_str_retain as *const u8);
        builder.symbol("lift_str_release", runtime::lift_str_release as *const u8);
        builder.symbol("lift_list_retain", runtime::lift_list_retain as *const u8);
        builder.symbol("lift_list_release", runtime::lift_list_release as *const u8);
        builder.symbol("lift_map_retain", runtime::lift_map_retain as *const u8);
        builder.symbol("lift_map_release", runtime::lift_map_release as *const u8);
        builder.symbol("lift_range_retain", runtime::lift_range_retain as *const u8);
        builder.symbol(
            "lift_range_release",
            runtime::lift_range_release as *const u8,
        );
        builder.symbol(
            "lift_struct_retain",
            runtime::lift_struct_retain as *const u8,
        );
        builder.symbol(
            "lift_struct_release",
            runtime::lift_struct_release as *const u8,
        );

        // Closure runtime
        builder.symbol("lift_closure_new", runtime::lift_closure_new as *const u8);
        builder.symbol(
            "lift_closure_set_capture",
            runtime::lift_closure_set_capture as *const u8,
        );
        builder.symbol(
            "lift_closure_get_capture",
            runtime::lift_closure_get_capture as *const u8,
        );
        builder.symbol(
            "lift_closure_get_fn",
            runtime::lift_closure_get_fn as *const u8,
        );
        builder.symbol(
            "lift_closure_retain",
            runtime::lift_closure_retain as *const u8,
        );
        builder.symbol(
            "lift_closure_release",
            runtime::lift_closure_release as *const u8,
        );

        // Create the JIT module
        let module = JITModule::new(builder);

        Ok(Self { module })
    }

    /// Compile and execute a Lift program
    pub fn compile_and_run(
        &mut self,
        expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<i64, Box<dyn Error>> {
        // Create code generator
        let mut codegen = CodeGenerator::new(&mut self.module);

        // Declare runtime functions in the module
        codegen.declare_runtime_functions()?;

        // Compile the program
        let func_id = codegen.compile_program(expr, symbols)?;

        // Finalize the module (perform linking)
        self.module.finalize_definitions()?;

        // Get the function pointer
        let code = self.module.get_finalized_function(func_id);

        // Cast to function pointer and execute. Wrap in catch_unwind so a
        // panic from JIT-emitted code (or runtime helpers it calls) doesn't
        // skip the immortal-string-pool cleanup. Lift's runtime library is
        // designed to NOT panic across the FFI boundary (see
        // `runtime::runtime_error`), so this is defense-in-depth.
        let main_fn = unsafe { std::mem::transmute::<_, fn() -> i64>(code) };
        let exec_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| main_fn()));

        // Always clean up the immortal string pool, even on panic.
        unsafe {
            runtime::lift_str_pool_cleanup();
        }

        match exec_result {
            Ok(result) => Ok(result),
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<&'static str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                    .unwrap_or("JIT-emitted code panicked");
                Err(format!("Runtime panic: {}", msg).into())
            }
        }
    }
}

impl Default for JITCompiler {
    fn default() -> Self {
        Self::new().expect("Failed to create JIT compiler")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{LiteralData, Operator, Span};

    #[test]
    fn test_compile_simple_literal() {
        let mut compiler = JITCompiler::new().unwrap();
        let expr = Expr::literal(LiteralData::Int(42));
        let mut symbols = SymbolTable::new();

        // Prepare the expression
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 42);
    }

    #[test]
    fn test_compile_simple_addition() {
        let mut compiler = JITCompiler::new().unwrap();

        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Int(10))),
            op: Operator::Add,
            right: Box::new(Expr::literal(LiteralData::Int(32))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 42);
    }

    #[test]
    fn test_compile_complex_arithmetic() {
        let mut compiler = JITCompiler::new().unwrap();

        // (10 + 5) * 2 = 30
        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::BinaryExpr {
                left: Box::new(Expr::literal(LiteralData::Int(10))),
                op: Operator::Add,
                right: Box::new(Expr::literal(LiteralData::Int(5))),
                span: Span::NONE,
            }),
            op: Operator::Mul,
            right: Box::new(Expr::literal(LiteralData::Int(2))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 30);
    }

    #[test]
    fn test_compile_if_true() {
        let mut compiler = JITCompiler::new().unwrap();

        let expr = Expr::If {
            cond: Box::new(Expr::literal(LiteralData::Bool(true))),
            then: Box::new(Expr::literal(LiteralData::Int(100))),
            final_else: Box::new(Expr::literal(LiteralData::Int(200))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 100);
    }

    #[test]
    fn test_compile_if_false() {
        let mut compiler = JITCompiler::new().unwrap();

        let expr = Expr::If {
            cond: Box::new(Expr::literal(LiteralData::Bool(false))),
            then: Box::new(Expr::literal(LiteralData::Int(100))),
            final_else: Box::new(Expr::literal(LiteralData::Int(200))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 200);
    }

    #[test]
    fn test_compile_if_with_comparison() {
        let mut compiler = JITCompiler::new().unwrap();

        let expr = Expr::If {
            cond: Box::new(Expr::BinaryExpr {
                left: Box::new(Expr::literal(LiteralData::Int(5))),
                op: Operator::Gt,
                right: Box::new(Expr::literal(LiteralData::Int(3))),
                span: Span::NONE,
            }),
            then: Box::new(Expr::literal(LiteralData::Int(42))),
            final_else: Box::new(Expr::literal(LiteralData::Int(0))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 42);
    }

    #[test]
    fn test_compile_comparison() {
        let mut compiler = JITCompiler::new().unwrap();

        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Int(10))),
            op: Operator::Gt,
            right: Box::new(Expr::literal(LiteralData::Int(5))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1); // true is represented as 1
    }

    #[test]
    fn test_compile_variable() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let x = 42; x }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "x".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(42))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Variable {
                    name: "x".to_string(),
                    index: (0, 0),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 42);
    }

    #[test]
    fn test_compile_variable_arithmetic() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let x = 10; let y = 20; x + y }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "x".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(10))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Let {
                    var_name: "y".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(20))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::BinaryExpr {
                    left: Box::new(Expr::Variable {
                        name: "x".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    op: Operator::Add,
                    right: Box::new(Expr::Variable {
                        name: "y".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 30);
    }

    #[test]
    fn test_compile_mutable_variable() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let var x = 5; x := 10; x }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "x".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(5))),
                    mutable: true,
                    span: Span::NONE,
                },
                Expr::Assign {
                    name: "x".to_string(),
                    value: Box::new(Expr::literal(LiteralData::Int(10))),
                    index: (0, 0),
                    span: Span::NONE,
                },
                Expr::Variable {
                    name: "x".to_string(),
                    index: (0, 0),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 10);
    }

    #[test]
    fn test_compile_variable_in_if() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let x = 5; if x > 3 { 100 } else { 200 } }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "x".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(5))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::If {
                    cond: Box::new(Expr::BinaryExpr {
                        left: Box::new(Expr::Variable {
                            name: "x".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        op: Operator::Gt,
                        right: Box::new(Expr::literal(LiteralData::Int(3))),
                        span: Span::NONE,
                    }),
                    then: Box::new(Expr::literal(LiteralData::Int(100))),
                    final_else: Box::new(Expr::literal(LiteralData::Int(200))),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 100);
    }

    #[test]
    fn test_compile_output_int() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(42); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::literal(LiteralData::Int(42))],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn test_compile_output_bool() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(true); output(false); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::literal(LiteralData::Bool(true))],
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::literal(LiteralData::Bool(false))],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn test_compile_output_float() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(3.14); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::literal(LiteralData::Flt(3.14))],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn test_compile_output_expression() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(2 + 3); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::literal(LiteralData::Int(2))),
                        op: Operator::Add,
                        right: Box::new(Expr::literal(LiteralData::Int(3))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn test_compile_string_literal() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output('Hello'); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::literal(LiteralData::Str("Hello".into()))],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn test_compile_string_concat() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output('Hello' + ' ' + 'World'); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::BinaryExpr {
                            left: Box::new(Expr::literal(LiteralData::Str("Hello".into()))),
                            op: Operator::Add,
                            right: Box::new(Expr::literal(LiteralData::Str(" ".into()))),
                            span: Span::NONE,
                        }),
                        op: Operator::Add,
                        right: Box::new(Expr::literal(LiteralData::Str("World".into()))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
    }

    #[test]
    fn test_compile_string_equality() {
        let mut compiler = JITCompiler::new().unwrap();

        // { if 'Hello' = 'Hello' { 1 } else { 0 } }
        let expr = Expr::Block {
            body: vec![Expr::If {
                cond: Box::new(Expr::BinaryExpr {
                    left: Box::new(Expr::literal(LiteralData::Str("Hello".into()))),
                    op: Operator::Eq,
                    right: Box::new(Expr::literal(LiteralData::Str("Hello".into()))),
                    span: Span::NONE,
                }),
                then: Box::new(Expr::literal(LiteralData::Int(1))),
                final_else: Box::new(Expr::literal(LiteralData::Int(0))),
                span: Span::NONE,
            }],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1);
    }

    #[test]
    fn test_compile_string_inequality() {
        let mut compiler = JITCompiler::new().unwrap();

        // { if 'Hello' <> 'World' { 1 } else { 0 } }
        let expr = Expr::Block {
            body: vec![Expr::If {
                cond: Box::new(Expr::BinaryExpr {
                    left: Box::new(Expr::literal(LiteralData::Str("Hello".into()))),
                    op: Operator::Neq,
                    right: Box::new(Expr::literal(LiteralData::Str("World".into()))),
                    span: Span::NONE,
                }),
                then: Box::new(Expr::literal(LiteralData::Int(1))),
                final_else: Box::new(Expr::literal(LiteralData::Int(0))),
                span: Span::NONE,
            }],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1);
    }

    #[test]
    fn test_compile_list_literal() {
        let mut compiler = JITCompiler::new().unwrap();

        // [10, 20, 30]
        let expr = Expr::ListLiteral {
            data_type: crate::syntax::DataType::Int,
            data: vec![
                Expr::literal(LiteralData::Int(10)),
                Expr::literal(LiteralData::Int(20)),
                Expr::literal(LiteralData::Int(30)),
            ],
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let _result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        // List returns pointer, so we can't easily assert the value
        // Just verify it compiles and runs
    }

    #[test]
    fn test_compile_list_indexing() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let nums = [10, 20, 30]; nums[1] }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "nums".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::List {
                        element_type: Box::new(crate::syntax::DataType::Int),
                    },
                    value: Box::new(Expr::ListLiteral {
                        data_type: crate::syntax::DataType::Int,
                        data: vec![
                            Expr::literal(LiteralData::Int(10)),
                            Expr::literal(LiteralData::Int(20)),
                            Expr::literal(LiteralData::Int(30)),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Index {
                    expr: Box::new(Expr::Variable {
                        name: "nums".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    index: Box::new(Expr::literal(LiteralData::Int(1))),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 20);
    }

    #[test]
    fn test_compile_map_literal() {
        let mut compiler = JITCompiler::new().unwrap();

        // #{1: 100, 2: 200}
        let expr = Expr::MapLiteral {
            key_type: crate::syntax::DataType::Int,
            value_type: crate::syntax::DataType::Int,
            data: vec![
                (
                    crate::syntax::KeyData::Int(1),
                    Expr::literal(LiteralData::Int(100)),
                ),
                (
                    crate::syntax::KeyData::Int(2),
                    Expr::literal(LiteralData::Int(200)),
                ),
            ],
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let _result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        // Map returns pointer, so we can't easily assert the value
        // Just verify it compiles and runs
    }

    #[test]
    fn test_compile_map_indexing() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let ages = #{1: 25, 2: 30}; ages[2] }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "ages".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Map {
                        key_type: Box::new(crate::syntax::DataType::Int),
                        value_type: Box::new(crate::syntax::DataType::Int),
                    },
                    value: Box::new(Expr::MapLiteral {
                        key_type: crate::syntax::DataType::Int,
                        value_type: crate::syntax::DataType::Int,
                        data: vec![
                            (
                                crate::syntax::KeyData::Int(1),
                                Expr::literal(LiteralData::Int(25)),
                            ),
                            (
                                crate::syntax::KeyData::Int(2),
                                Expr::literal(LiteralData::Int(30)),
                            ),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Index {
                    expr: Box::new(Expr::Variable {
                        name: "ages".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    index: Box::new(Expr::literal(LiteralData::Int(2))),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 30);
    }

    #[test]
    fn test_compile_list_with_expressions() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let nums = [1 + 1, 2 * 3, 10 - 4]; nums[2] }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "nums".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::List {
                        element_type: Box::new(crate::syntax::DataType::Int),
                    },
                    value: Box::new(Expr::ListLiteral {
                        data_type: crate::syntax::DataType::Int,
                        data: vec![
                            Expr::BinaryExpr {
                                left: Box::new(Expr::literal(LiteralData::Int(1))),
                                op: Operator::Add,
                                right: Box::new(Expr::literal(LiteralData::Int(1))),
                                span: Span::NONE,
                            },
                            Expr::BinaryExpr {
                                left: Box::new(Expr::literal(LiteralData::Int(2))),
                                op: Operator::Mul,
                                right: Box::new(Expr::literal(LiteralData::Int(3))),
                                span: Span::NONE,
                            },
                            Expr::BinaryExpr {
                                left: Box::new(Expr::literal(LiteralData::Int(10))),
                                op: Operator::Sub,
                                right: Box::new(Expr::literal(LiteralData::Int(4))),
                                span: Span::NONE,
                            },
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Index {
                    expr: Box::new(Expr::Variable {
                        name: "nums".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    index: Box::new(Expr::literal(LiteralData::Int(2))),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 6); // 10 - 4 = 6
    }

    #[test]
    fn test_compile_list_bool() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let flags = [true, false, true]; if flags[1] { 100 } else { 200 } }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "flags".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::List {
                        element_type: Box::new(crate::syntax::DataType::Bool),
                    },
                    value: Box::new(Expr::ListLiteral {
                        data_type: crate::syntax::DataType::Bool,
                        data: vec![
                            Expr::literal(LiteralData::Bool(true)),
                            Expr::literal(LiteralData::Bool(false)),
                            Expr::literal(LiteralData::Bool(true)),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::If {
                    cond: Box::new(Expr::Index {
                        expr: Box::new(Expr::Variable {
                            name: "flags".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        index: Box::new(Expr::literal(LiteralData::Int(1))),
                        span: Span::NONE,
                    }),
                    then: Box::new(Expr::literal(LiteralData::Int(100))),
                    final_else: Box::new(Expr::literal(LiteralData::Int(200))),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 200); // flags[1] is false, so else branch
    }

    #[test]
    fn test_compile_list_string() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let names = ['Alice', 'Bob', 'Carol']; output(names[1]); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "names".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::List {
                        element_type: Box::new(crate::syntax::DataType::Str),
                    },
                    value: Box::new(Expr::ListLiteral {
                        data_type: crate::syntax::DataType::Str,
                        data: vec![
                            Expr::literal(LiteralData::Str("Alice".into())),
                            Expr::literal(LiteralData::Str("Bob".into())),
                            Expr::literal(LiteralData::Str("Carol".into())),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::Index {
                        expr: Box::new(Expr::Variable {
                            name: "names".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        index: Box::new(Expr::literal(LiteralData::Int(1))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should print "Bob"
    }

    // NOTE: String keys for maps don't work yet because the runtime uses pointer equality
    // rather than string content equality. This would require string interning or
    // calling lift_str_eq in the map lookup. Leaving as a future enhancement.
    // #[test]
    // fn test_compile_map_string_keys() { ... }

    #[test]
    fn test_compile_map_bool_keys() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let vals = #{true: 100, false: 200}; vals[false] }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "vals".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Map {
                        key_type: Box::new(crate::syntax::DataType::Bool),
                        value_type: Box::new(crate::syntax::DataType::Int),
                    },
                    value: Box::new(Expr::MapLiteral {
                        key_type: crate::syntax::DataType::Bool,
                        value_type: crate::syntax::DataType::Int,
                        data: vec![
                            (
                                crate::syntax::KeyData::Bool(true),
                                Expr::literal(LiteralData::Int(100)),
                            ),
                            (
                                crate::syntax::KeyData::Bool(false),
                                Expr::literal(LiteralData::Int(200)),
                            ),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Index {
                    expr: Box::new(Expr::Variable {
                        name: "vals".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    index: Box::new(Expr::literal(LiteralData::Bool(false))),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 200);
    }

    #[test]
    fn test_compile_len_string() {
        let mut compiler = JITCompiler::new().unwrap();

        // len('Hello')
        let expr = Expr::Len {
            expr: Box::new(Expr::literal(LiteralData::Str("Hello".into()))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 5);
    }

    #[test]
    fn test_compile_len_list() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let nums = [10, 20, 30]; len(nums) }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "nums".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::List {
                        element_type: Box::new(crate::syntax::DataType::Int),
                    },
                    value: Box::new(Expr::ListLiteral {
                        data_type: crate::syntax::DataType::Int,
                        data: vec![
                            Expr::literal(LiteralData::Int(10)),
                            Expr::literal(LiteralData::Int(20)),
                            Expr::literal(LiteralData::Int(30)),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Len {
                    expr: Box::new(Expr::Variable {
                        name: "nums".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 3);
    }

    #[test]
    fn test_compile_len_map() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let ages = #{1: 25, 2: 30, 3: 35}; len(ages) }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "ages".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Map {
                        key_type: Box::new(crate::syntax::DataType::Int),
                        value_type: Box::new(crate::syntax::DataType::Int),
                    },
                    value: Box::new(Expr::MapLiteral {
                        key_type: crate::syntax::DataType::Int,
                        value_type: crate::syntax::DataType::Int,
                        data: vec![
                            (
                                crate::syntax::KeyData::Int(1),
                                Expr::literal(LiteralData::Int(25)),
                            ),
                            (
                                crate::syntax::KeyData::Int(2),
                                Expr::literal(LiteralData::Int(30)),
                            ),
                            (
                                crate::syntax::KeyData::Int(3),
                                Expr::literal(LiteralData::Int(35)),
                            ),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Len {
                    expr: Box::new(Expr::Variable {
                        name: "ages".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }),
                    span: Span::NONE,
                },
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 3);
    }

    #[test]
    fn test_compile_and_operator_true_true() {
        let mut compiler = JITCompiler::new().unwrap();

        // true and true = true (1)
        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Bool(true))),
            op: Operator::And,
            right: Box::new(Expr::literal(LiteralData::Bool(true))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1); // true
    }

    #[test]
    fn test_compile_and_operator_true_false() {
        let mut compiler = JITCompiler::new().unwrap();

        // true and false = false (0)
        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Bool(true))),
            op: Operator::And,
            right: Box::new(Expr::literal(LiteralData::Bool(false))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0); // false
    }

    #[test]
    fn test_compile_and_operator_false_false() {
        let mut compiler = JITCompiler::new().unwrap();

        // false and false = false (0)
        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Bool(false))),
            op: Operator::And,
            right: Box::new(Expr::literal(LiteralData::Bool(false))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0); // false
    }

    #[test]
    fn test_compile_or_operator_true_false() {
        let mut compiler = JITCompiler::new().unwrap();

        // true or false = true (1)
        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Bool(true))),
            op: Operator::Or,
            right: Box::new(Expr::literal(LiteralData::Bool(false))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1); // true
    }

    #[test]
    fn test_compile_or_operator_false_false() {
        let mut compiler = JITCompiler::new().unwrap();

        // false or false = false (0)
        let expr = Expr::BinaryExpr {
            left: Box::new(Expr::literal(LiteralData::Bool(false))),
            op: Operator::Or,
            right: Box::new(Expr::literal(LiteralData::Bool(false))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0); // false
    }

    #[test]
    fn test_compile_logical_in_if_condition() {
        let mut compiler = JITCompiler::new().unwrap();

        // if (5 > 3) and (10 < 20) { 100 } else { 200 }
        let expr = Expr::If {
            cond: Box::new(Expr::BinaryExpr {
                left: Box::new(Expr::BinaryExpr {
                    left: Box::new(Expr::literal(LiteralData::Int(5))),
                    op: Operator::Gt,
                    right: Box::new(Expr::literal(LiteralData::Int(3))),
                    span: Span::NONE,
                }),
                op: Operator::And,
                right: Box::new(Expr::BinaryExpr {
                    left: Box::new(Expr::literal(LiteralData::Int(10))),
                    op: Operator::Lt,
                    right: Box::new(Expr::literal(LiteralData::Int(20))),
                    span: Span::NONE,
                }),
                span: Span::NONE,
            }),
            then: Box::new(Expr::literal(LiteralData::Int(100))),
            final_else: Box::new(Expr::literal(LiteralData::Int(200))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 100); // Both conditions true, so then branch
    }

    #[test]
    fn test_compile_logical_or_in_if_condition() {
        let mut compiler = JITCompiler::new().unwrap();

        // if (5 < 3) or (10 < 20) { 100 } else { 200 }
        let expr = Expr::If {
            cond: Box::new(Expr::BinaryExpr {
                left: Box::new(Expr::BinaryExpr {
                    left: Box::new(Expr::literal(LiteralData::Int(5))),
                    op: Operator::Lt,
                    right: Box::new(Expr::literal(LiteralData::Int(3))),
                    span: Span::NONE,
                }),
                op: Operator::Or,
                right: Box::new(Expr::BinaryExpr {
                    left: Box::new(Expr::literal(LiteralData::Int(10))),
                    op: Operator::Lt,
                    right: Box::new(Expr::literal(LiteralData::Int(20))),
                    span: Span::NONE,
                }),
                span: Span::NONE,
            }),
            then: Box::new(Expr::literal(LiteralData::Int(100))),
            final_else: Box::new(Expr::literal(LiteralData::Int(200))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 100); // Second condition true, so then branch
    }

    #[test]
    fn test_compile_float_addition() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(3.14 + 2.86); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::literal(LiteralData::Flt(3.14))),
                        op: Operator::Add,
                        right: Box::new(Expr::literal(LiteralData::Flt(2.86))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output 6.0
    }

    #[test]
    fn test_compile_float_arithmetic() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(10.5 - 2.5); output(4.0 * 2.5); output(9.0 / 3.0); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::literal(LiteralData::Flt(10.5))),
                        op: Operator::Sub,
                        right: Box::new(Expr::literal(LiteralData::Flt(2.5))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::literal(LiteralData::Flt(4.0))),
                        op: Operator::Mul,
                        right: Box::new(Expr::literal(LiteralData::Flt(2.5))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::literal(LiteralData::Flt(9.0))),
                        op: Operator::Div,
                        right: Box::new(Expr::literal(LiteralData::Flt(3.0))),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output 8.0, 10.0, 3.0
    }

    #[test]
    fn test_compile_float_comparison_gt() {
        let mut compiler = JITCompiler::new().unwrap();

        // if 3.5 > 2.1 { 1 } else { 0 }
        let expr = Expr::If {
            cond: Box::new(Expr::BinaryExpr {
                left: Box::new(Expr::literal(LiteralData::Flt(3.5))),
                op: Operator::Gt,
                right: Box::new(Expr::literal(LiteralData::Flt(2.1))),
                span: Span::NONE,
            }),
            then: Box::new(Expr::literal(LiteralData::Int(1))),
            final_else: Box::new(Expr::literal(LiteralData::Int(0))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1); // true
    }

    #[test]
    fn test_compile_float_comparison_eq() {
        let mut compiler = JITCompiler::new().unwrap();

        // if 3.0 = 3.0 { 1 } else { 0 }
        let expr = Expr::If {
            cond: Box::new(Expr::BinaryExpr {
                left: Box::new(Expr::literal(LiteralData::Flt(3.0))),
                op: Operator::Eq,
                right: Box::new(Expr::literal(LiteralData::Flt(3.0))),
                span: Span::NONE,
            }),
            then: Box::new(Expr::literal(LiteralData::Int(1))),
            final_else: Box::new(Expr::literal(LiteralData::Int(0))),
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 1); // true
    }

    #[test]
    fn test_compile_float_in_variable() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let pi = 3.14159; let radius = 2.0; output(pi * radius * radius); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "pi".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Flt,
                    value: Box::new(Expr::literal(LiteralData::Flt(3.14159))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Let {
                    var_name: "radius".to_string(),
                    index: (0, 0),
                    data_type: crate::syntax::DataType::Flt,
                    value: Box::new(Expr::literal(LiteralData::Flt(2.0))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::BinaryExpr {
                        left: Box::new(Expr::BinaryExpr {
                            left: Box::new(Expr::Variable {
                                name: "pi".to_string(),
                                index: (0, 0),
                                span: Span::NONE,
                            }),
                            op: Operator::Mul,
                            right: Box::new(Expr::Variable {
                                name: "radius".to_string(),
                                index: (0, 0),
                                span: Span::NONE,
                            }),
                            span: Span::NONE,
                        }),
                        op: Operator::Mul,
                        right: Box::new(Expr::Variable {
                            name: "radius".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output approximately 12.56636 (pi * r^2)
    }

    #[test]
    fn test_compile_range_literal() {
        let mut compiler = JITCompiler::new().unwrap();

        // { output(1..10); 0 }
        let expr = Expr::Block {
            body: vec![
                Expr::Output {
                    data: vec![Expr::Range {
                        start: LiteralData::Int(1),
                        end: LiteralData::Int(10),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output 1..10
    }

    #[test]
    fn test_compile_range_with_variables() {
        let mut compiler = JITCompiler::new().unwrap();

        // { let start = 5; let end = 15; let r = start..end; output(r); 0 }
        use crate::syntax::DataType;
        let expr = Expr::Block {
            body: vec![
                Expr::Let {
                    var_name: "start".to_string(),
                    index: (0, 0),
                    data_type: DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(5))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Let {
                    var_name: "end".to_string(),
                    index: (0, 0),
                    data_type: DataType::Int,
                    value: Box::new(Expr::literal(LiteralData::Int(15))),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Let {
                    var_name: "r".to_string(),
                    index: (0, 0),
                    data_type: DataType::Range,
                    value: Box::new(Expr::BinaryExpr {
                        left: Box::new(Expr::Variable {
                            name: "start".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        op: Operator::Range,
                        right: Box::new(Expr::Variable {
                            name: "end".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        span: Span::NONE,
                    }),
                    mutable: false,
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::Variable {
                        name: "r".to_string(),
                        index: (0, 0),
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output 5..15
    }

    #[test]
    fn test_compile_simple_function() {
        use crate::syntax::{DataType, Function};

        let mut compiler = JITCompiler::new().unwrap();

        // function get_five(): Int { 5 };
        // output(get_five());
        // 0
        let expr = Expr::Program {
            body: vec![
                // Define function
                Expr::DefineFunction {
                    fn_name: "get_five".to_string(),
                    index: (0, 0),
                    value: Box::new(Expr::Lambda {
                        value: Function {
                            params: vec![],
                            return_type: DataType::Int,
                            body: Box::new(Expr::literal(LiteralData::Int(5))),
                            receiver_type: None,
                            builtin: None,
                        },
                        environment: 0,
                        span: Span::NONE,
                    }),
                    span: Span::NONE,
                },
                // Call function and output
                Expr::Output {
                    data: vec![Expr::Call {
                        fn_name: "get_five".to_string(),
                        index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: 5
    }

    #[test]
    fn test_compile_function_with_params() {
        use crate::syntax::{DataType, Function, KeywordArg, Param};

        let mut compiler = JITCompiler::new().unwrap();

        // function add(x: Int, y: Int): Int { x + y };
        // output(add(x: 3, y: 4));
        // 0
        let expr = Expr::Program {
            body: vec![
                // Define function
                Expr::DefineFunction {
                    fn_name: "add".to_string(),
                    index: (0, 0),
                    value: Box::new(Expr::Lambda {
                        value: Function {
                            params: vec![
                                Param {
                                    name: "x".to_string(),
                                    data_type: DataType::Int,
                                    index: (0, 0),
                                    copy: false,
                                    span: Span::NONE,
                                },
                                Param {
                                    name: "y".to_string(),
                                    data_type: DataType::Int,
                                    index: (0, 0),
                                    copy: false,
                                    span: Span::NONE,
                                },
                            ],
                            return_type: DataType::Int,
                            body: Box::new(Expr::BinaryExpr {
                                left: Box::new(Expr::Variable {
                                    name: "x".to_string(),
                                    index: (0, 0),
                                    span: Span::NONE,
                                }),
                                op: Operator::Add,
                                right: Box::new(Expr::Variable {
                                    name: "y".to_string(),
                                    index: (0, 0),
                                    span: Span::NONE,
                                }),
                                span: Span::NONE,
                            }),
                            receiver_type: None,
                            builtin: None,
                        },
                        environment: 0,
                        span: Span::NONE,
                    }),
                    span: Span::NONE,
                },
                // Call function and output
                Expr::Output {
                    data: vec![Expr::Call {
                        fn_name: "add".to_string(),
                        index: (0, 0),
                        args: vec![
                            KeywordArg {
                                name: "x".to_string(),
                                value: Expr::literal(LiteralData::Int(3)),
                                span: Span::NONE,
                            },
                            KeywordArg {
                                name: "y".to_string(),
                                value: Expr::literal(LiteralData::Int(4)),
                                span: Span::NONE,
                            },
                        ],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: 7
    }

    #[test]
    fn test_compile_recursive_factorial() {
        use crate::syntax::{DataType, Function, KeywordArg, Param};

        let mut compiler = JITCompiler::new().unwrap();

        // function factorial(n: Int): Int {
        //     if n <= 1 { 1 } else { n * factorial(n: n - 1) }
        // };
        // output(factorial(n: 5));
        // 0
        let expr = Expr::Program {
            body: vec![
                // Define recursive function
                Expr::DefineFunction {
                    fn_name: "factorial".to_string(),
                    index: (0, 0),
                    value: Box::new(Expr::Lambda {
                        value: Function {
                            params: vec![Param {
                                name: "n".to_string(),
                                data_type: DataType::Int,
                                index: (0, 0),
                                copy: false,
                                span: Span::NONE,
                            }],
                            return_type: DataType::Int,
                            body: Box::new(Expr::If {
                                cond: Box::new(Expr::BinaryExpr {
                                    left: Box::new(Expr::Variable {
                                        name: "n".to_string(),
                                        index: (0, 0),
                                        span: Span::NONE,
                                    }),
                                    op: Operator::Lte,
                                    right: Box::new(Expr::literal(LiteralData::Int(1))),
                                    span: Span::NONE,
                                }),
                                then: Box::new(Expr::literal(LiteralData::Int(1))),
                                final_else: Box::new(Expr::BinaryExpr {
                                    left: Box::new(Expr::Variable {
                                        name: "n".to_string(),
                                        index: (0, 0),
                                        span: Span::NONE,
                                    }),
                                    op: Operator::Mul,
                                    right: Box::new(Expr::Call {
                                        fn_name: "factorial".to_string(),
                                        index: (0, 0),
                                        args: vec![KeywordArg {
                                            name: "n".to_string(),
                                            value: Expr::BinaryExpr {
                                                left: Box::new(Expr::Variable {
                                                    name: "n".to_string(),
                                                    index: (0, 0),
                                                    span: Span::NONE,
                                                }),
                                                op: Operator::Sub,
                                                right: Box::new(Expr::literal(LiteralData::Int(1))),
                                                span: Span::NONE,
                                            },
                                            span: Span::NONE,
                                        }],
                                        span: Span::NONE,
                                    }),
                                    span: Span::NONE,
                                }),
                                span: Span::NONE,
                            }),
                            receiver_type: None,
                            builtin: None,
                        },
                        environment: 0,
                        span: Span::NONE,
                    }),
                    span: Span::NONE,
                },
                // Call function and output
                Expr::Output {
                    data: vec![Expr::Call {
                        fn_name: "factorial".to_string(),
                        index: (0, 0),
                        args: vec![KeywordArg {
                            name: "n".to_string(),
                            value: Expr::literal(LiteralData::Int(5)),
                            span: Span::NONE,
                        }],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: 120
    }

    #[test]
    fn test_compile_str_upper() {
        use crate::syntax::DataType;

        let mut compiler = JITCompiler::new().unwrap();

        // let s = 'hello';
        // output(s.upper());
        // 0
        let expr = Expr::Program {
            body: vec![
                Expr::Let {
                    var_name: "s".to_string(),
                    value: Box::new(Expr::literal(LiteralData::Str("hello".into()))),
                    mutable: false,
                    index: (0, 0),
                    data_type: DataType::Str,
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::MethodCall {
                        receiver: Box::new(Expr::Variable {
                            name: "s".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        method_name: "upper".to_string(),
                        fn_index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: HELLO
    }

    #[test]
    fn test_compile_str_substring() {
        use crate::syntax::KeywordArg;

        let mut compiler = JITCompiler::new().unwrap();

        // output('Hello World'.substring(start: 0, end: 5));
        // 0
        let expr = Expr::Program {
            body: vec![
                Expr::Output {
                    data: vec![Expr::MethodCall {
                        receiver: Box::new(Expr::literal(LiteralData::Str("Hello World".into()))),
                        method_name: "substring".to_string(),
                        fn_index: (0, 0),
                        args: vec![
                            KeywordArg {
                                name: "start".to_string(),
                                value: Expr::literal(LiteralData::Int(0)),
                                span: Span::NONE,
                            },
                            KeywordArg {
                                name: "end".to_string(),
                                value: Expr::literal(LiteralData::Int(5)),
                                span: Span::NONE,
                            },
                        ],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: Hello
    }

    #[test]
    fn test_compile_list_first() {
        use crate::syntax::DataType;

        let mut compiler = JITCompiler::new().unwrap();

        // output([10, 20, 30].first());
        // 0
        let expr = Expr::Program {
            body: vec![
                Expr::Output {
                    data: vec![Expr::MethodCall {
                        receiver: Box::new(Expr::ListLiteral {
                            data_type: DataType::Int,
                            data: vec![
                                Expr::literal(LiteralData::Int(10)),
                                Expr::literal(LiteralData::Int(20)),
                                Expr::literal(LiteralData::Int(30)),
                            ],
                            span: Span::NONE,
                        }),
                        method_name: "first".to_string(),
                        fn_index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: 10
    }

    #[test]
    fn test_compile_list_reverse() {
        use crate::syntax::DataType;

        let mut compiler = JITCompiler::new().unwrap();

        // let nums = [1, 2, 3];
        // let rev = nums.reverse();
        // output(rev.first());
        // 0
        let expr = Expr::Program {
            body: vec![
                Expr::Let {
                    var_name: "nums".to_string(),
                    value: Box::new(Expr::ListLiteral {
                        data_type: DataType::Int,
                        data: vec![
                            Expr::literal(LiteralData::Int(1)),
                            Expr::literal(LiteralData::Int(2)),
                            Expr::literal(LiteralData::Int(3)),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    index: (0, 0),
                    data_type: DataType::List {
                        element_type: Box::new(DataType::Int),
                    },
                    span: Span::NONE,
                },
                Expr::Let {
                    var_name: "rev".to_string(),
                    value: Box::new(Expr::MethodCall {
                        receiver: Box::new(Expr::Variable {
                            name: "nums".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        method_name: "reverse".to_string(),
                        fn_index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    index: (0, 0),
                    data_type: DataType::List {
                        element_type: Box::new(DataType::Int),
                    },
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::MethodCall {
                        receiver: Box::new(Expr::Variable {
                            name: "rev".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        method_name: "first".to_string(),
                        fn_index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: 3
    }

    #[test]
    fn test_compile_map_keys() {
        use crate::syntax::{DataType, KeyData};

        let mut compiler = JITCompiler::new().unwrap();

        // let m = #{1: 10, 2: 20};
        // let k = m.keys();
        // output(k.first());
        // 0
        let expr = Expr::Program {
            body: vec![
                Expr::Let {
                    var_name: "m".to_string(),
                    value: Box::new(Expr::MapLiteral {
                        key_type: DataType::Int,
                        value_type: DataType::Int,
                        data: vec![
                            (KeyData::Int(1), Expr::literal(LiteralData::Int(10))),
                            (KeyData::Int(2), Expr::literal(LiteralData::Int(20))),
                        ],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    index: (0, 0),
                    data_type: DataType::Map {
                        key_type: Box::new(DataType::Int),
                        value_type: Box::new(DataType::Int),
                    },
                    span: Span::NONE,
                },
                Expr::Let {
                    var_name: "k".to_string(),
                    value: Box::new(Expr::MethodCall {
                        receiver: Box::new(Expr::Variable {
                            name: "m".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        method_name: "keys".to_string(),
                        fn_index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }),
                    mutable: false,
                    index: (0, 0),
                    data_type: DataType::List {
                        element_type: Box::new(DataType::Int),
                    },
                    span: Span::NONE,
                },
                Expr::Output {
                    data: vec![Expr::MethodCall {
                        receiver: Box::new(Expr::Variable {
                            name: "k".to_string(),
                            index: (0, 0),
                            span: Span::NONE,
                        }),
                        method_name: "first".to_string(),
                        fn_index: (0, 0),
                        args: vec![],
                        span: Span::NONE,
                    }],
                    span: Span::NONE,
                },
                Expr::literal(LiteralData::Int(0)),
            ],
            environment: 0,
            span: Span::NONE,
        };

        let mut symbols = SymbolTable::new();
        let mut expr_mut = expr.clone();
        expr_mut.prepare(&mut symbols).unwrap();

        let result = compiler.compile_and_run(&expr_mut, &symbols).unwrap();
        assert_eq!(result, 0);
        // Should output: 1 (first key)
    }

    // ----- String / collection semantics (docs/SEMANTICS.md) through the JIT -----

    /// Parse, prepare and JIT-run a program, returning its final value.
    fn jit_eval(src: &str) -> i64 {
        let mut ast = crate::grammar::ProgramParser::new()
            .parse(src)
            .unwrap_or_else(|e| panic!("{src}: parse error: {e}"));
        let mut symbols = SymbolTable::new();
        ast.prepare(&mut symbols)
            .unwrap_or_else(|errs| panic!("{src}: {errs:?}"));
        JITCompiler::new()
            .unwrap()
            .compile_and_run(&ast, &symbols)
            .unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    #[test]
    fn test_compile_str_len_counts_characters() {
        assert_eq!(jit_eval("len('héllo')"), 5);
        assert_eq!(jit_eval("len('日本語')"), 3);
        assert_eq!(jit_eval("len('')"), 0);
        assert_eq!(jit_eval("len('hi' + ' there')"), 8);
    }

    #[test]
    fn test_compile_str_escapes() {
        assert_eq!(jit_eval(r"len('it\'s')"), 4);
        assert_eq!(jit_eval(r"len('a\\b')"), 3);
        assert_eq!(jit_eval(r"len('x\ty\n')"), 4);
        assert_eq!(
            jit_eval(r"if 'it\'s' = 'it' + '\'' + 's' { 1 } else { 0 }"),
            1
        );
    }

    #[test]
    fn test_compile_str_equality_compares_content() {
        assert_eq!(jit_eval("if 'ab' + 'c' = 'abc' { 1 } else { 0 }"), 1);
        assert_eq!(jit_eval("if 'abc' <> 'abd' { 1 } else { 0 }"), 1);
        assert_eq!(
            jit_eval("let a = 'x' + 'y'; let b = 'xy'; if a = b { 1 } else { 0 }"),
            1
        );
    }

    #[test]
    fn test_compile_str_substring_uses_character_indices() {
        assert_eq!(
            jit_eval("if 'héllo'.substring(start: 1, end: 3) = 'él' { 1 } else { 0 }"),
            1
        );
        assert_eq!(jit_eval("len('héllo'.substring(start: 5, end: 5))"), 0);
    }

    #[test]
    fn test_compile_str_upper_lower_unicode() {
        assert_eq!(
            jit_eval("if 'straße'.upper() = 'STRASSE' { 1 } else { 0 }"),
            1
        );
        assert_eq!(jit_eval("if 'ÄÖ'.lower() = 'äö' { 1 } else { 0 }"), 1);
    }

    #[test]
    fn test_compile_str_split_join_replace_trim() {
        assert_eq!(jit_eval("len('a,b,,c'.split(delimiter: ','))"), 4);
        assert_eq!(
            jit_eval(
                "if 'a,b,c'.split(delimiter: ',').join(separator: '-') = 'a-b-c' { 1 } else { 0 }"
            ),
            1
        );
        assert_eq!(
            jit_eval("if 'hello'.replace(old: 'l', new: 'LL') = 'heLLLLo' { 1 } else { 0 }"),
            1
        );
        assert_eq!(jit_eval("if '  pad  '.trim() = 'pad' { 1 } else { 0 }"), 1);
        assert_eq!(jit_eval("if ''.is_empty() { 1 } else { 0 }"), 1);
    }

    #[test]
    fn test_compile_map_keys_ordered_by_key_value() {
        // Bindings are annotated: the type checker does not yet infer the
        // element type of a method-call result for indexing.
        assert_eq!(
            jit_eval(
                "let k: List of Int = #{2: 'a', 10: 'b', 1: 'c'}.keys(); k[0] * 100 + k[1] * 10 + k[2]"
            ),
            130
        );
        assert_eq!(
            jit_eval(
                "let v: List of Str = #{2: 'a', 10: 'b', 1: 'c'}.values(); if v.first() = 'c' { 1 } else { 0 }"
            ),
            1
        );
        assert_eq!(
            jit_eval(
                "let k: List of Str = #{'b': 1, 'a': 2}.keys(); if k.first() = 'a' { 1 } else { 0 }"
            ),
            1
        );
    }

    #[test]
    fn test_compile_map_string_key_lookup_by_content() {
        assert_eq!(jit_eval("let m = #{'b': 1, 'a': 2}; m['a'] + m['b']"), 3);
        assert_eq!(jit_eval("let m = #{'ab': 7}; m['a' + 'b']"), 7);
        assert_eq!(
            jit_eval("if #{'ab': 7}.contains_key(key: 'a' + 'b') { 1 } else { 0 }"),
            1
        );
    }

    #[test]
    fn test_compile_list_contains_and_slice() {
        assert_eq!(
            jit_eval("if ['a', 'b'].contains(item: 'b') { 1 } else { 0 }"),
            1
        );
        assert_eq!(
            jit_eval("if [1, 2, 3].contains(item: 4) { 1 } else { 0 }"),
            0
        );
        assert_eq!(
            jit_eval("let s = [1, 2, 3].slice(start: 1, end: 3); s.first() + s.last()"),
            5
        );
        assert_eq!(jit_eval("len([1, 2, 3].slice(start: 3, end: 3))"), 0);
    }
}
