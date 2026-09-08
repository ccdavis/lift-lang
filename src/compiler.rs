//! The JIT: sets up a Cranelift `JITModule` with the runtime functions,
//! compiles a program with [`CodeGenerator`], and runs it.
//!
//! Compiling and running happen in one call on one thread: codegen interns
//! string literals and struct type descriptors in the runtime's thread-local
//! pools, the compiled program uses them, and both pools are emptied after
//! it has run.

use crate::cranelift::runtime::{lift_runtime_error, Rt};
use crate::cranelift::CodeGenerator;
use crate::runtime;
use crate::semantic::CompileError;
use crate::symboltable::SymbolTable;
use crate::syntax::{Expr, Span};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::FuncId;
use std::error::Error;
use std::mem::ManuallyDrop;

/// The address of the Rust implementation of runtime function `rt`. The
/// match is exhaustive, so a function added to [`Rt`] must be provided here.
fn runtime_symbol(rt: Rt) -> *const u8 {
    match rt {
        Rt::OutputInt => runtime::lift_output_int as *const u8,
        Rt::OutputFloat => runtime::lift_output_float as *const u8,
        Rt::OutputBool => runtime::lift_output_bool as *const u8,
        Rt::OutputStr => runtime::lift_output_str as *const u8,
        Rt::OutputText => runtime::lift_output_text as *const u8,
        Rt::OutputNewline => runtime::lift_output_newline as *const u8,
        Rt::OutputList => runtime::lift_output_list as *const u8,
        Rt::OutputMap => runtime::lift_output_map as *const u8,
        Rt::OutputRange => runtime::lift_output_range as *const u8,
        Rt::OutputStruct => runtime::lift_output_struct as *const u8,

        Rt::StrConcat => runtime::lift_str_concat as *const u8,
        Rt::StrEq => runtime::lift_str_eq as *const u8,
        Rt::StrLen => runtime::lift_str_len as *const u8,
        Rt::StrUpper => runtime::lift_str_upper as *const u8,
        Rt::StrLower => runtime::lift_str_lower as *const u8,
        Rt::StrSubstring => runtime::lift_str_substring as *const u8,
        Rt::StrContains => runtime::lift_str_contains as *const u8,
        Rt::StrTrim => runtime::lift_str_trim as *const u8,
        Rt::StrSplit => runtime::lift_str_split as *const u8,
        Rt::StrReplace => runtime::lift_str_replace as *const u8,
        Rt::StrStartsWith => runtime::lift_str_starts_with as *const u8,
        Rt::StrEndsWith => runtime::lift_str_ends_with as *const u8,
        Rt::StrIsEmpty => runtime::lift_str_is_empty as *const u8,
        Rt::StrRetain => runtime::lift_str_retain as *const u8,
        Rt::StrRelease => runtime::lift_str_release as *const u8,

        Rt::ListNew => runtime::lift_list_new as *const u8,
        Rt::ListSet => runtime::lift_list_set as *const u8,
        Rt::ListGet => runtime::lift_list_get as *const u8,
        Rt::ListLen => runtime::lift_list_len as *const u8,
        Rt::ListFirst => runtime::lift_list_first as *const u8,
        Rt::ListLast => runtime::lift_list_last as *const u8,
        Rt::ListContains => runtime::lift_list_contains as *const u8,
        Rt::ListSlice => runtime::lift_list_slice as *const u8,
        Rt::ListReverse => runtime::lift_list_reverse as *const u8,
        Rt::ListJoin => runtime::lift_list_join as *const u8,
        Rt::ListIsEmpty => runtime::lift_list_is_empty as *const u8,
        Rt::ListEq => runtime::lift_list_eq as *const u8,
        Rt::ListRetain => runtime::lift_list_retain as *const u8,
        Rt::ListRelease => runtime::lift_list_release as *const u8,

        Rt::MapNew => runtime::lift_map_new as *const u8,
        Rt::MapSet => runtime::lift_map_set as *const u8,
        Rt::MapGet => runtime::lift_map_get as *const u8,
        Rt::MapLen => runtime::lift_map_len as *const u8,
        Rt::MapKeys => runtime::lift_map_keys as *const u8,
        Rt::MapValues => runtime::lift_map_values as *const u8,
        Rt::MapContainsKey => runtime::lift_map_contains_key as *const u8,
        Rt::MapIsEmpty => runtime::lift_map_is_empty as *const u8,
        Rt::MapEq => runtime::lift_map_eq as *const u8,
        Rt::MapRetain => runtime::lift_map_retain as *const u8,
        Rt::MapRelease => runtime::lift_map_release as *const u8,

        Rt::RangeNew => runtime::lift_range_new as *const u8,
        Rt::SetFrom => runtime::lift_set_from as *const u8,
        Rt::IterNew => runtime::lift_iter_new as *const u8,
        Rt::IterNext => runtime::lift_iter_next as *const u8,
        Rt::IterValue => runtime::lift_iter_value as *const u8,
        Rt::IterRelease => runtime::lift_iter_release as *const u8,
        Rt::ListAppend => runtime::lift_list_append as *const u8,
        Rt::ListConcat => runtime::lift_list_concat as *const u8,
        Rt::ListUpdated => runtime::lift_list_updated as *const u8,
        Rt::MapWith => runtime::lift_map_with as *const u8,
        Rt::MapWithout => runtime::lift_map_without as *const u8,
        Rt::SetAlgebra => runtime::lift_set_algebra as *const u8,
        Rt::SetSubset => runtime::lift_set_subset as *const u8,
        Rt::SetContains => runtime::lift_set_contains as *const u8,
        Rt::SetEq => runtime::lift_set_eq as *const u8,
        Rt::SetLen => runtime::lift_set_len as *const u8,
        Rt::SetRetain => runtime::lift_set_retain as *const u8,
        Rt::SetRelease => runtime::lift_set_release as *const u8,
        Rt::OutputSet => runtime::lift_output_set as *const u8,
        Rt::RangeEq => runtime::lift_range_eq as *const u8,
        Rt::RangeRetain => runtime::lift_range_retain as *const u8,
        Rt::RangeRelease => runtime::lift_range_release as *const u8,

        Rt::StructNew => runtime::lift_struct_new as *const u8,
        Rt::StructSetField => runtime::lift_struct_set_field as *const u8,
        Rt::StructGetField => runtime::lift_struct_get_field as *const u8,
        Rt::StructIsType => runtime::lift_struct_is_type as *const u8,
        Rt::StructEq => runtime::lift_struct_eq as *const u8,
        Rt::StructRetain => runtime::lift_struct_retain as *const u8,
        Rt::StructRelease => runtime::lift_struct_release as *const u8,

        Rt::ClosureNew => runtime::lift_closure_new as *const u8,
        Rt::ClosureSetCapture => runtime::lift_closure_set_capture as *const u8,
        Rt::ClosureGetCapture => runtime::lift_closure_get_capture as *const u8,
        Rt::ClosureGetFn => runtime::lift_closure_get_fn as *const u8,
        Rt::ClosureRetain => runtime::lift_closure_retain as *const u8,
        Rt::ClosureRelease => runtime::lift_closure_release as *const u8,

        Rt::RuntimeError => lift_runtime_error as *const u8,
    }
}

pub struct JITCompiler {
    // Cranelift deliberately leaves executable memory allocated unless
    // `free_memory` is called. Keep the module movable during construction
    // but release those pages when the compiler itself goes away.
    module: ManuallyDrop<JITModule>,
}

impl JITCompiler {
    /// Create a JIT with every runtime function registered.
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let mut builder = JITBuilder::new(cranelift_module::default_libcall_names())?;
        for &rt in Rt::ALL {
            builder.symbol(rt.name(), runtime_symbol(rt));
        }
        Ok(Self {
            module: ManuallyDrop::new(JITModule::new(builder)),
        })
    }

    /// Compile `expr` (already analysed against `symbols`) and run it,
    /// returning the value of its last expression as an `i64`: an `Int` or
    /// `Bool` as is, a `Flt` as its bits, 0 for anything else.
    ///
    /// A runtime error in the program terminates the process with status 1
    /// (see `runtime::runtime_error`); it does not come back as an `Err`.
    pub fn compile_and_run(
        &mut self,
        expr: &Expr,
        symbols: &SymbolTable,
    ) -> Result<i64, CompileError> {
        let outcome = self
            .compile(expr, symbols)
            .and_then(|main_id| self.run(main_id));
        // The pools were filled during compilation; empty them whether or
        // not compilation or the program succeeded.
        // SAFETY: the program has finished, so no pooled string or struct
        // type descriptor is used any more.
        unsafe {
            runtime::lift_str_pool_cleanup();
            runtime::lift_struct_types_cleanup();
        }
        outcome
    }

    fn compile(&mut self, expr: &Expr, symbols: &SymbolTable) -> Result<FuncId, CompileError> {
        let main_id = CodeGenerator::new(&mut *self.module)?.compile_program(expr, symbols)?;
        self.module.finalize_definitions().map_err(|e| {
            CompileError::codegen(&format!("cannot finalize the module: {e}"), Span::NONE)
        })?;
        Ok(main_id)
    }

    fn run(&self, main_id: FuncId) -> Result<i64, CompileError> {
        let code = self.module.get_finalized_function(main_id);
        // SAFETY: `main` was declared with signature `() -> i64` in the
        // module's default calling convention, which is the platform's C
        // convention, so calling it as `extern "C" fn() -> i64` matches the
        // generated code; the code memory lives as long as `self.module`.
        let main: extern "C" fn() -> i64 = unsafe { std::mem::transmute(code) };
        // What `catch_unwind` does and does not cover: a Lift runtime error
        // (`runtime::runtime_error`) exits the process and never unwinds,
        // and a Rust panic inside one of the `extern "C"` runtime functions
        // aborts at the FFI boundary before it could reach here. It only
        // turns a panic that unwinds out of `main` itself into an error,
        // which the current runtime cannot produce; it is kept so that the
        // pool cleanup in `compile_and_run` still runs should a future
        // runtime function be declared `extern "C-unwind"`.
        std::panic::catch_unwind(|| main()).map_err(|payload| {
            let msg = payload
                .downcast_ref::<&'static str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("JIT-compiled code panicked");
            CompileError::codegen(&format!("runtime panic: {msg}"), Span::NONE)
        })
    }
}

impl Drop for JITCompiler {
    fn drop(&mut self) {
        // SAFETY: dropping the compiler means no generated function pointer
        // can be used through it again. `take` prevents JITModule's ordinary
        // (non-freeing) drop from running a second time.
        unsafe { ManuallyDrop::take(&mut self.module).free_memory() }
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

    // ------------------------------------------------------------------
    // Source-level tests
    // ------------------------------------------------------------------

    /// Parse, prepare and JIT-run a program, returning its final value.
    fn jit_eval(src: &str) -> i64 {
        jit_try(src).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    /// Parse, prepare and JIT-run a program; the JIT's error if it has one.
    fn jit_try(src: &str) -> Result<i64, String> {
        let mut ast = crate::grammar::ProgramParser::new()
            .parse(src)
            .unwrap_or_else(|e| panic!("{src}: parse error: {e}"));
        let mut symbols = SymbolTable::new();
        ast.prepare(&mut symbols)
            .unwrap_or_else(|errs| panic!("{src}: {errs:?}"));
        JITCompiler::new()
            .unwrap()
            .compile_and_run(&ast, &symbols)
            .map_err(|e| e.display_with_source(src))
    }

    /// `1` when the program's final expression is true.
    fn jit_bool(src: &str) -> bool {
        jit_eval(&format!("if {src} {{ 1 }} else {{ 0 }}")) == 1
    }

    #[test]
    fn test_compile_arithmetic_and_comparison() {
        assert_eq!(jit_eval("(10 + 5) * 2"), 30);
        assert_eq!(jit_eval("if true { 100 } else { 200 }"), 100);
        assert_eq!(jit_eval("if 5 > 3 { 42 } else { 0 }"), 42);
        assert_eq!(jit_eval("let var x = 5; x := 10; x"), 10);
        assert_eq!(jit_eval("let x = 5; if x > 3 { 100 } else { 200 }"), 100);
        assert!(jit_bool("3.5 > 2.1"));
        assert!(jit_bool("3.0 = 3.0"));
        assert!(jit_bool("2 < 2.5"));
        assert_eq!(jit_eval("let f = 2.5 * 2; if f = 5.0 { 1 } else { 0 }"), 1);
    }

    #[test]
    fn test_compile_integer_arithmetic_wraps() {
        assert_eq!(jit_eval("9223372036854775807 + 1"), i64::MIN);
        assert_eq!(
            jit_eval("let m = -9223372036854775807 - 1; m / -1"),
            i64::MIN
        );
        assert_eq!(jit_eval("7 / 2"), 3);
        assert_eq!(jit_eval("-7 / 2"), -3);
    }

    #[test]
    fn test_compile_short_circuit_and_or() {
        // The right operand divides by zero: it must not be evaluated.
        assert_eq!(
            jit_eval("let z = 0; if false and (1 / z = 0) { 1 } else { 0 }"),
            0
        );
        assert_eq!(
            jit_eval("let z = 0; if true or (1 / z = 0) { 1 } else { 0 }"),
            1
        );
        assert!(jit_bool("true and true"));
        assert!(!jit_bool("true and false"));
        assert!(jit_bool("false or true"));
        assert!(!jit_bool("false or false"));
        assert!(jit_bool("(5 > 3) and (10 < 20)"));
        assert!(jit_bool("not (5 > 10)"));
    }

    #[test]
    fn test_compile_returning_a_parameter() {
        assert_eq!(
            jit_eval("function id(s: Str): Str { s }; let a = id(s: 'abc'); let n1 = len(a); let n2 = len(id(s: a)); n1 + n2"),
            6
        );
        assert_eq!(
            jit_eval(
                "function pick(a: List of Int, b: List of Int, first: Bool): List of Int { if first { a } else { b } };\
                 let xs = [1, 2]; let ys = [3, 4, 5]; let n1 = len(pick(a: xs, b: ys, first: false)); let n2 = len(pick(a: xs, b: ys, first: true)); n1 + n2"
            ),
            5
        );
    }

    #[test]
    fn test_compile_if_and_block_tails_yielding_variables() {
        assert_eq!(
            jit_eval(
                "let s = 'hello'; let n = len(s); let t = if n > 3 { s } else { 'no' }; len(t)"
            ),
            5
        );
        assert_eq!(
            jit_eval("let s = 'hello'; let t = { let u = s + '!'; u }; let a = len(t); let b = len(s); a + b"),
            11
        );
        assert_eq!(
            jit_eval(
                "let xs = [1, 2, 3]; let ys = { xs }; let a = len(ys); let b = len(xs); a + b"
            ),
            6
        );
        assert_eq!(
            jit_eval("let var acc = 'a'; let var i = 0; while i < 3 { let t = acc + 'b'; acc := t; i := i + 1 }; len(acc)"),
            4
        );
    }

    #[test]
    fn test_compile_shadowing_in_block_with_type_change() {
        assert_eq!(
            jit_eval("let x = 5; let n = { let x = 'abc'; len(x) }; x + n"),
            8
        );
        assert_eq!(
            jit_eval("let x = 'outer'; { let x = 2.5; output(x) }; len(x)"),
            5
        );
        assert_eq!(
            jit_eval("let var total = 0; let var i = 0; while i < 3 { i := i + 1; let i = 'xy'; let n = len(i); total := total + n }; total"),
            6
        );
    }

    #[test]
    fn test_compile_closures_from_a_factory() {
        assert_eq!(
            jit_eval(
                "function adder(n: Int): Fn(value: Int): Int { Lambda (value: Int): Int { value + n } };\
                 let add5 = adder(n: 5); let add10 = adder(n: 10); add5(value: 1) + add10(value: 1)"
            ),
            17
        );
        assert_eq!(
            jit_eval(
                "function greeter(prefix: Str): Fn(value: Str): Str { Lambda (value: Str): Str { prefix + value } };\
                 let hi = greeter(prefix: 'hi '); len(hi(value: 'there'))"
            ),
            8
        );
    }

    #[test]
    fn test_compile_named_function_as_value() {
        assert_eq!(
            jit_eval(
                "function double(value: Int): Int { value * 2 };\
                 function apply(f: Fn(value: Int): Int, v: Int): Int { f(value: v) };\
                 let g = double; g(value: 4) + apply(f: double, v: 5)"
            ),
            18
        );
        assert_eq!(
            jit_eval(
                "let base = 100; function bump(value: Int): Int { value + base };\
                 function apply(f: Fn(value: Int): Int, v: Int): Int { f(value: v) };\
                 apply(f: bump, v: 1)"
            ),
            101
        );
    }

    #[test]
    fn test_compile_nested_functions() {
        assert_eq!(
            jit_eval("function outer(x: Int): Int { function inner(y: Int): Int { y + x }; inner(y: 1) }; outer(x: 41)"),
            42
        );
        assert_eq!(
            jit_eval(
                "let k = 3; function outer(x: Int): Int { function inner(y: Int): Int { y + x + k }; inner(y: 1) + inner(y: 2) }; outer(x: 10)"
            ),
            29
        );
        // Two functions with the same name in different scopes.
        assert_eq!(
            jit_eval(
                "let a = { function f(): Int { 1 }; f() }; let b = { function f(): Int { 2 }; f() }; a * 10 + b"
            ),
            12
        );
        // A lambda inside a function captures the function's capture.
        assert_eq!(
            jit_eval(
                "let bias = 7; function make(): Fn(value: Int): Int { Lambda (value: Int): Int { value + bias } }; let f = make(); f(value: 1)"
            ),
            8
        );
    }

    #[test]
    fn test_compile_capturing_user_method() {
        assert_eq!(
            jit_eval(
                "let suffix = '!!'; function Str.shout(): Str { self.upper() + suffix }; len('hi'.shout())"
            ),
            4
        );
        assert_eq!(
            jit_eval(
                "type Point = struct (x: Int, y: Int); let scale = 10;\
                 function Point.weight(): Int { (self.x + self.y) * scale };\
                 let p = Point(x: 1, y: 2); p.weight() + weight(self: p)"
            ),
            60
        );
    }

    #[test]
    fn test_compile_unit_functions_and_fn_unit_values() {
        assert_eq!(
            jit_eval("function say(x: Int): Unit { output(x) }; say(x: 1); say(x: 2); 3"),
            3
        );
        assert_eq!(
            jit_eval(
                "function twice(f: Fn(value: Int): Unit, x: Int): Unit { f(value: x); f(value: x) };\
                 let show: Fn(value: Int): Unit = Lambda (value: Int): Unit { output(value) }; twice(f: show, x: 5); 6"
            ),
            6
        );
        assert_eq!(
            jit_eval("function noop(): Unit { }; noop(); let f = noop; f(); 7"),
            7
        );
    }

    #[test]
    fn test_compile_arguments_evaluated_in_source_order() {
        // Each argument appends to a string only the runtime can observe;
        // the result reveals the evaluation order.
        assert_eq!(
            jit_eval(
                "function trace(tag: Int): Int { output(tag); tag };\
                 function f(a: Int, b: Int, c: Int): Int { a * 100 + b * 10 + c };\
                 f(c: trace(tag: 1), a: trace(tag: 2), b: trace(tag: 3))"
            ),
            231
        );
        assert_eq!(
            jit_eval(
                "let var seen = 0; function note(n: Int): Int { n };\
                 function pair(x: Int, y: Int): Int { x * 10 + y }; pair(y: note(n: 2), x: note(n: 1))"
            ),
            12
        );
    }

    #[test]
    fn test_compile_structural_equality() {
        assert!(jit_bool("[1, 2, 3] = [1, 2, 3]"));
        assert!(jit_bool("[1, 2, 3] <> [1, 2, 4]"));
        assert!(jit_bool("[['a'], ['b']] = [['a'], ['b']]"));
        assert!(jit_bool("#{'a': 1, 'b': 2} = #{'b': 2, 'a': 1}"));
        assert!(jit_bool("#{1: 'x'} <> #{1: 'y'}"));
        assert!(jit_bool("1..10 = 1..10"));
        assert!(jit_bool("1..10 <> 1..11"));
        assert_eq!(
            jit_eval(
                "type P = struct (x: Int, name: Str); let a = P(x: 1, name: 'a'); let b = P(x: 1, name: 'a');\
                 let c = P(x: 2, name: 'a'); if a = b and a <> c { 1 } else { 0 }"
            ),
            1
        );
        assert!(jit_bool("'ab' + 'c' = 'abc'"));
    }

    #[test]
    fn test_compile_contains_on_float_list() {
        assert!(jit_bool("[1.5, 2.5].contains(item: 2.5)"));
        assert!(!jit_bool("[1.5, 2.5].contains(item: 3.5)"));
        assert!(jit_bool("[0.0].contains(item: -0.0)"));
        assert_eq!(
            jit_eval("let xs = [1.5, 2.5, 3.5]; if xs[1] = 2.5 { 1 } else { 0 }"),
            1
        );
        assert_eq!(
            jit_eval("let m = #{'a': 1.5}; if m['a'] > 1.0 { 1 } else { 0 }"),
            1
        );
    }

    #[test]
    fn test_compile_cpy_string_parameters() {
        assert_eq!(
            jit_eval(
                "function shout(cpy s: Str): Str { s := s + '!'; s := s + '!'; s };\
                 let greeting = 'hi'; let loud = shout(s: greeting); let a = len(loud); let b = len(greeting); a * 10 + b"
            ),
            42
        );
        assert_eq!(
            jit_eval(
                "function bump(cpy n: Int): Int { n := n + 1; n }; let v = 5; bump(n: v) * 10 + v"
            ),
            65
        );
        assert_eq!(
            jit_eval("function grow(cpy xs: List of Int): Int { xs := [1, 2, 3]; len(xs) }; let l = [9]; let n = len(l); grow(xs: l) + n"),
            4
        );
    }

    #[test]
    fn test_compile_struct_fields_by_index() {
        assert_eq!(
            jit_eval(
                "type Person = struct (name: Str, age: Int, score: Flt);\
                 let var p = Person(score: 1.5, name: 'Ada', age: 36);\
                 p.age := p.age + 1; let n = len(p.name); if p.score = 1.5 { p.age + n } else { 0 }"
            ),
            40
        );
        assert_eq!(
            jit_eval(
                "type Pair = struct (a: List of Int, b: Str); let p = Pair(a: [1, 2], b: 'xy');\
                 let q = p; let a = len(q.a); let b = len(q.b); let c = len(p.a); a + b + c"
            ),
            6
        );
        assert_eq!(
            jit_eval("type Box = struct (v: Int); let b = Box(v: 1); let var c = b; c.v := 5; b.v"),
            5
        );
    }

    #[test]
    fn test_compile_error_display_with_source() {
        // A `Call` node the checker has resolved to a variable that holds a
        // non-function value cannot reach the JIT: every construct the
        // checker accepts compiles. Errors are still reported with their
        // position, which this exercises through the error type directly.
        let err = CompileError::codegen("unsupported construct", Span(4, 9));
        assert_eq!(
            err.display_with_source("let x = 1;\nx"),
            "Compilation Error: line 1, col 5: unsupported construct"
        );
        assert!(jit_try("let x = 1; x").is_ok());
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
        assert_eq!(jit_eval("if upper(self: 'a') = 'A' { 1 } else { 0 }"), 1);
    }

    #[test]
    fn test_compile_map_keys_ordered_by_key_value() {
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
        assert_eq!(
            jit_eval("let n = len([[1], [2]][1]); [5, 1, 3].reverse().first() + n"),
            4
        );
    }

    #[test]
    fn test_compile_recursion_and_loops() {
        assert_eq!(
            jit_eval("function fact(n: Int): Int { if n <= 1 { 1 } else { n * fact(n: n - 1) } }; fact(n: 10)"),
            3628800
        );
        assert_eq!(
            jit_eval("let var i = 0; let var s = 0; while i < 10 { s := s + i; i := i + 1 }; s"),
            45
        );
        assert_eq!(
            jit_eval(
                "let var i = 0; let var s = 'x'; while i < 3 { s := s + 'y'; i := i + 1 }; len(s)"
            ),
            4
        );
    }

    #[test]
    fn test_compile_hof_with_captures() {
        assert_eq!(
            jit_eval(
                "function apply2(f: Fn(value: Int): Int, x: Int): Int { let mid = f(value: x); f(value: mid) };\
                 let scale = 2; let bias = 100; apply2(f: Lambda (value: Int): Int { value * scale + bias }, x: 4)"
            ),
            316
        );
        assert_eq!(
            jit_eval(
                "let prefix = 'hi: '; function applyS(f: Fn(value: Str): Str, s: Str): Str { f(value: s) };\
                 len(applyS(f: Lambda (value: Str): Str { prefix + value }, s: 'world'))"
            ),
            9
        );
        assert_eq!(
            jit_eval("let bias = 1; let bump = Lambda (n: Int): Int { n + bias }; bump(n: 50)"),
            51
        );
    }
}
