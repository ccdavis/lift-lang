//! Tests of the interpreter's evaluation model — call frames, closures,
//! argument evaluation — and of the runtime rules in docs/SEMANTICS.md that
//! are the interpreter's to implement: wrapping arithmetic, division by
//! zero, short-circuit `and`/`or`, struct reference semantics, structural
//! equality, map ordering, the call-depth limit and positioned errors.
//!
//! `output` writes to the process's stdout, so tests that observe what it
//! prints run the built binary; everything else drives the interpreter in
//! process.

use lift_lang::grammar;
use lift_lang::interpreter::{Interpreter, RuntimeError, CALL_DEPTH_LIMIT};
use lift_lang::symboltable::SymbolTable;
use lift_lang::value::Value;
use std::process::Command;

fn run(src: &str) -> Result<Value, RuntimeError> {
    let mut ast = grammar::ProgramParser::new()
        .parse(src)
        .unwrap_or_else(|e| panic!("{src}: parse error: {e}"));
    let mut symbols = SymbolTable::new();
    if let Err(errors) = ast.prepare(&mut symbols) {
        let messages: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        panic!("{src}: {}", messages.join("\n"));
    }
    ast.interpret(&symbols)
}

fn eval(src: &str) -> Value {
    run(src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

fn eval_err(src: &str) -> RuntimeError {
    match run(src) {
        Err(e) => e,
        Ok(v) => panic!("{src}: expected a runtime error, got {v}"),
    }
}

/// Run `src` with the built `lift-lang` binary (interpreter mode) and return
/// `(stdout, stderr, exit status)`.
fn cli(src: &str) -> (String, String, Option<i32>) {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lift-interpreter-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("prog{n}.lt"));
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lift-lang"))
        .arg(&file)
        .output()
        .expect("run lift-lang");
    let _ = std::fs::remove_file(&file);
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code(),
    )
}

// ----- Calls and frames ------------------------------------------------------

#[test]
fn recursive_function_with_a_local() {
    // Every activation has its own `local`; a shared frame gave -80 here.
    let src = "
        function f(n: Int): Int {
            let local = n;
            if n <= 0 { 0 } else { local + f(n: n - 1) }
        };
        f(n: 4)";
    assert_eq!(eval(src), Value::Int(10));
}

#[test]
fn fibonacci() {
    let src = "
        function fib(n: Int): Int {
            if n < 2 { n } else { fib(n: n - 1) + fib(n: n - 2) }
        };
        fib(n: 10)";
    assert_eq!(eval(src), Value::Int(55));
}

#[test]
fn nested_calls_of_the_same_function() {
    let src = "function add(a: Int, b: Int): Int { a + b }; add(a: 1, b: add(a: 20, b: 300))";
    assert_eq!(eval(src), Value::Int(321));
}

#[test]
fn arguments_bind_by_name_whatever_their_order() {
    let src = "function sub(a: Int, b: Int): Int { a - b }; sub(b: 1, a: 10)";
    assert_eq!(eval(src), Value::Int(9));
    // Built-in methods too, in both call syntaxes (UFCS names `self` first).
    assert_eq!(
        eval("'hello'.substring(end: 4, start: 1)"),
        Value::from("ell")
    );
    assert_eq!(
        eval("substring(self: 'hello', end: 4, start: 1)"),
        Value::from("ell")
    );
}

#[test]
fn closures_from_a_factory_keep_separate_captures() {
    let src = "
        function make_adder(n: Int): Fn(value: Int): Int {
            Lambda (value: Int): Int { value + n }
        };
        let add1 = make_adder(n: 1);
        let add10 = make_adder(n: 10);
        [add1(value: 5), add10(value: 5), add1(value: 100)]";
    assert_eq!(
        eval(src),
        Value::list(vec![Value::Int(6), Value::Int(15), Value::Int(101)])
    );
}

#[test]
fn closure_sees_the_frame_it_was_created_in_not_the_callers() {
    let src = "
        let x = 1;
        function get_x(): Int { x };
        function shadow(x: Int): Int { get_x() };
        shadow(x: 99)";
    assert_eq!(eval(src), Value::Int(1));
}

#[test]
fn named_function_as_a_value() {
    let src = "
        function double(value: Int): Int { value * 2 };
        function apply(f: Fn(value: Int): Int, x: Int): Int { f(value: x) };
        let g = double;
        apply(f: g, x: 21) + g(value: 1)";
    assert_eq!(eval(src), Value::Int(44));
}

#[test]
fn calls_through_a_function_value_bind_by_label() {
    // Source order differs from declaration order; labels determine the ABI
    // positions for indirect calls just as they do for direct calls.
    let src = "
        function sub(left: Int, right: Int): Int { left - right };
        function apply(f: Fn(left: Int, right: Int): Int): Int { f(right: 10, left: 1) };
        apply(f: sub)";
    assert_eq!(eval(src), Value::Int(-9));
}

#[test]
fn methods_on_user_types_and_builtins_chain() {
    let src = "
        type P = struct (x: Int, y: Int);
        function P.sum(): Int { self.x + self.y };
        function Str.exclaim(): Str { self + '!' };
        let p = P(x: 2, y: 3);
        [p.sum(), sum(self: p), len('hi'.exclaim().upper()), len(exclaim(self: 'yo'))]";
    assert_eq!(
        eval(src),
        Value::list(vec![
            Value::Int(5),
            Value::Int(5),
            Value::Int(3),
            Value::Int(3)
        ])
    );
}

#[test]
fn cpy_parameter_is_a_mutable_binding_of_the_argument() {
    let src = "
        function inc(cpy x: Int): Int { x := x + 1; x };
        let v = 5;
        [inc(x: v), v]";
    assert_eq!(eval(src), Value::list(vec![Value::Int(6), Value::Int(5)]));
}

#[test]
fn blocks_get_fresh_frames_each_iteration() {
    let src = "
        let var i = 0;
        let var total = 0;
        while i < 3 {
            let square = i * i;
            total := total + square;
            i := i + 1
        };
        total";
    assert_eq!(eval(src), Value::Int(5));
}

// ----- Evaluation order and short-circuiting ---------------------------------

#[test]
fn arguments_are_evaluated_in_source_order() {
    let src = "
        function show(x: Int): Int { output(x); x };
        function sub(a: Int, b: Int): Int { a - b };
        output(sub(b: show(x: 1), a: show(x: 2)))";
    let (stdout, _, status) = cli(src);
    assert_eq!(status, Some(0));
    assert_eq!(stdout, "1\n2\n1\nUnit\n");
}

#[test]
fn and_and_or_short_circuit() {
    let src = "
        function boom(): Bool { output('evaluated'); true };
        output(false and boom());
        output(true or boom());
        output(true and boom());
        output(false or boom())";
    let (stdout, _, status) = cli(src);
    assert_eq!(status, Some(0));
    assert_eq!(
        stdout,
        "false\ntrue\n'evaluated'\ntrue\n'evaluated'\ntrue\nUnit\n"
    );
}

// ----- Arithmetic ------------------------------------------------------------

#[test]
fn integer_arithmetic_wraps() {
    assert_eq!(eval("9223372036854775807 + 1"), Value::Int(i64::MIN));
    assert_eq!(eval("0 - 9223372036854775807 - 2"), Value::Int(i64::MAX));
    assert_eq!(eval("4611686018427387904 * 2"), Value::Int(i64::MIN));
}

#[test]
fn division_by_zero_is_a_runtime_error_with_a_position() {
    let src = "let x = 5;\nlet y = x / 0;\noutput(y)";
    let err = eval_err(src);
    assert_eq!(err.message, "Division by zero");
    assert_eq!(
        err.display_with_source(src),
        "Runtime error: line 2, col 9: Division by zero"
    );
    // Float division is IEEE and does not fail.
    assert_eq!(eval("1.0 / 0.0"), Value::Flt(f64::INFINITY));
}

#[test]
fn int_and_flt_mix_in_arithmetic_and_comparison() {
    assert_eq!(eval("1 + 2.5"), Value::Flt(3.5));
    assert_eq!(eval("7 / 2.0"), Value::Flt(3.5));
    assert_eq!(eval("3 > 2.5"), Value::Bool(true));
    assert_eq!(eval("2.5 <= 2"), Value::Bool(false));
}

// ----- Structs ---------------------------------------------------------------

#[test]
fn struct_assignment_aliases_the_value() {
    let src = "
        type P = struct (x: Int, y: Int);
        let var a = P(x: 1, y: 2);
        let b = a;
        a.x := 99;
        [b.x, a.x]";
    assert_eq!(eval(src), Value::list(vec![Value::Int(99), Value::Int(99)]));
}

#[test]
fn struct_passed_to_a_function_is_shared() {
    let src = "
        type P = struct (x: Int, y: Int);
        function bump(cpy p: P): Int { p.x := p.x + 1; p.x };
        let var a = P(x: 1, y: 2);
        bump(p: a);
        a.x";
    assert_eq!(eval(src), Value::Int(2));
}

#[test]
fn struct_display_and_field_order() {
    let src = "type P = struct (name: Str, age: Int); P(age: 30, name: 'Al')";
    assert_eq!(eval(src).to_string(), "P { age: 30, name: 'Al' }");
}

// ----- Equality --------------------------------------------------------------

#[test]
fn equality_is_structural_for_every_type() {
    let src = "
        type P = struct (x: Int, y: Int);
        [
            [1, 2] = [1, 2],
            [1, 2] = [1, 3],
            #{'a': [1]} = #{'a': [1]},
            #{'a': 1} = #{'b': 1},
            (1..3) = (1..3),
            (1..3) <> (1..4),
            P(x: 1, y: 2) = P(y: 2, x: 1),
            P(x: 1, y: 2) <> P(x: 1, y: 3),
            1 = 1.0,
            'ab' + 'c' = 'abc'
        ]";
    let expected = [true, false, true, false, true, true, true, true, true, true];
    assert_eq!(
        eval(src),
        Value::list(expected.iter().map(|b| Value::Bool(*b)).collect())
    );
}

// ----- Maps and output -------------------------------------------------------

#[test]
fn maps_are_ordered_by_key() {
    assert_eq!(
        eval("#{3: 'c', 1: 'a', 2: 'b'}").to_string(),
        "{1:'a',2:'b',3:'c'}"
    );
    assert_eq!(
        eval("#{'b': 1, 'a': 2}.keys()"),
        Value::list(vec![Value::from("a"), Value::from("b")])
    );
    assert_eq!(
        eval("#{'b': 1, 'a': 2}.values()"),
        Value::list(vec![Value::Int(2), Value::Int(1)])
    );
    assert_eq!(eval("#{true: 1, false: 0}").to_string(), "{false:0,true:1}");
}

#[test]
fn output_separates_values_with_single_spaces() {
    // Each value is followed by one space, then the line ends; this is the
    // JIT runtime's format today and the two backends must agree.
    let (stdout, _, status) = cli("output(1, 'a', [1, 2], 2.5, true);\noutput('x')");
    assert_eq!(status, Some(0));
    assert_eq!(stdout, "1 'a' [1,2] 2.5 true\n'x'\nUnit\n");
}

#[test]
fn output_prints_values_before_a_failing_argument() {
    let (stdout, stderr, status) = cli("let xs = [1];\noutput('before', xs[3])");
    assert_eq!(status, Some(1));
    assert_eq!(stdout, "'before'");
    assert_eq!(
        stderr.trim_end(),
        "Runtime error: line 2, col 18: Index 3 out of bounds for list of length 1"
    );
}

#[test]
fn function_values_display_their_type() {
    assert_eq!(
        eval("function f(a: Int, b: Str): Bool { true }; f").to_string(),
        "<fn(a: Int, b: Str): Bool>"
    );
}

// ----- Errors ----------------------------------------------------------------

#[test]
fn runtime_errors_carry_the_failing_expressions_span() {
    let src = "let m = #{'a': 1};\nlet k = 'zz';\n  m[k]";
    let err = eval_err(src);
    assert_eq!(err.message, "Key 'zz' not found in map");
    assert_eq!(err.to_string(), "Key 'zz' not found in map");
    assert_eq!(
        err.display_with_source(src),
        "Runtime error: line 3, col 3: Key 'zz' not found in map"
    );

    let src = "'héllo'.substring(start: 3, end: 1)";
    assert_eq!(
        eval_err(src).display_with_source(src),
        "Runtime error: line 1, col 1: substring indices out of range: start=3, end=1, length=5"
    );
}

#[test]
fn call_depth_limit_is_a_runtime_error() {
    // The interpreter needs a stack like the CLI's to reach the limit.
    let handle = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let src = format!(
                "function down(n: Int): Int {{ if n <= 0 {{ 0 }} else {{ down(n: n - 1) }} }};\n\
                 output(down(n: {}));\n\
                 down(n: {})",
                CALL_DEPTH_LIMIT - 1,
                CALL_DEPTH_LIMIT
            );
            let err = eval_err(&src);
            assert_eq!(
                err.message,
                format!("call depth limit of {CALL_DEPTH_LIMIT} exceeded")
            );
            // The failing call is the recursive one inside `down`.
            assert!(
                err.display_with_source(&src)
                    .starts_with("Runtime error: line 1, col 53:"),
                "{}",
                err.display_with_source(&src)
            );
        })
        .unwrap();
    handle.join().unwrap();
}

// ----- Sessions --------------------------------------------------------------

#[test]
fn interpreter_keeps_definitions_across_runs() {
    let parser = grammar::ProgramPartExprParser::new();
    let mut symbols = SymbolTable::new();
    let mut interpreter = Interpreter::new();
    let mut step = |src: &str| {
        let mut ast = parser.parse(src).unwrap();
        ast.prepare(&mut symbols).unwrap();
        interpreter.run(&ast, &symbols).unwrap()
    };
    assert_eq!(step("let base = 40"), Value::Unit);
    assert_eq!(step("function add(n: Int): Int { n + base }"), Value::Unit);
    assert_eq!(step("let var total = add(n: 1)"), Value::Unit);
    assert_eq!(step("total := total + 1"), Value::Unit);
    assert_eq!(step("total"), Value::Int(42));
    assert_eq!(step("{ let base = 0; add(n: 2) }"), Value::Int(42));
}
