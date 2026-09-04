//! JIT tests that need a separate process: a runtime error terminates the
//! program (so its exit status and message are only visible from outside),
//! and `output` writes straight to stdout (so the exact text is only
//! visible from outside). Each program is run through the built `lift-lang`
//! binary under both backends.

use std::process::Command;

struct CliRun {
    stdout: String,
    stderr: String,
    status: Option<i32>,
}

fn cli(src: &str, compile: bool) -> CliRun {
    let dir = std::env::temp_dir().join(format!(
        "lift-jit-cli-tests-{}-{}",
        std::process::id(),
        if compile { "jit" } else { "interp" }
    ));
    std::fs::create_dir_all(&dir).unwrap();
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = dir.join(format!("prog{n}.lt"));
    std::fs::write(&file, src).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lift-lang"));
    if compile {
        cmd.arg("--compile");
    }
    let out = cmd.arg(&file).output().expect("run lift-lang");
    let _ = std::fs::remove_file(&file);
    CliRun {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        status: out.status.code(),
    }
}

/// Run under both backends, require both to succeed and print the same
/// stdout, and return it.
fn both_backends(src: &str) -> String {
    let interp = cli(src, false);
    let jit = cli(src, true);
    assert_eq!(
        interp.status,
        Some(0),
        "interpreter failed on {src}: {}",
        interp.stderr
    );
    assert_eq!(jit.status, Some(0), "JIT failed on {src}: {}", jit.stderr);
    assert_eq!(interp.stdout, jit.stdout, "backends disagree on {src}");
    interp.stdout
}

#[test]
fn jit_division_by_zero_is_a_runtime_error() {
    let src = "let z = 0; output(1); output(10 / z); output(2)";
    let jit = cli(src, true);
    assert_eq!(jit.status, Some(1), "{}", jit.stderr);
    assert_eq!(jit.stdout, "1\n", "output before the error is flushed");
    assert!(
        jit.stderr.contains("Runtime error: Division by zero"),
        "{}",
        jit.stderr
    );
    let interp = cli(src, false);
    assert_eq!(interp.status, jit.status);
    assert_eq!(interp.stdout, jit.stdout);
}

#[test]
fn jit_division_by_zero_inside_a_function_and_a_loop() {
    let src = "function div(a: Int, b: Int): Int { a / b };\
               let var i = 2; while i >= 0 { output(div(a: 6, b: i)); i := i - 1 }";
    let jit = cli(src, true);
    assert_eq!(jit.status, Some(1), "{}", jit.stderr);
    assert_eq!(jit.stdout, "3\n6\n");
    assert!(jit.stderr.contains("Division by zero"), "{}", jit.stderr);
}

/// A codegen failure is a positioned `CompileError` (kind `Codegen`), so the
/// CLI prints it with a line and column like every other error. No user
/// program reaches codegen with an unsupported construct any more, so the
/// rendering is checked on the error value directly.
#[test]
fn jit_codegen_error_is_reported_with_its_position() {
    use lift_lang::semantic::CompileError;
    use lift_lang::syntax::Span;
    let src = "let x = 1;\nlet y = boom";
    let err = CompileError::codegen("cannot compile this", Span(19, 23));
    let shown = err.display_with_source(src);
    assert!(shown.contains("line 2, col 9"), "got: {shown}");
    assert!(shown.contains("cannot compile this"), "got: {shown}");
}

#[test]
fn jit_unit_functions_and_fn_unit_values_agree_with_the_interpreter() {
    let out = both_backends(
        "function say(x: Int): Unit { output('say', x) };\
         function twice(f: Fn(Int): Unit, x: Int): Unit { f(x: x); f(x: x) };\
         say(x: 1); twice(f: Lambda (n: Int): Unit { output('n', n) }, x: 2);\
         let show: Fn(Str): Unit = Lambda (s: Str): Unit { output(s) }; show(s: 'done')",
    );
    assert_eq!(out, "'say' 1\n'n' 2\n'n' 2\n'done'\nUnit\n");
}

#[test]
fn jit_struct_output_and_equality_agree_with_the_interpreter() {
    let out = both_backends(
        "type Person = struct (name: Str, age: Int, tags: List of Str);\
         let var p = Person(tags: ['x', 'y'], name: 'Ada', age: 36);\
         p.age := p.age + 1; output(p, p.name, p.tags, p.age);\
         let q = p; q.age; output(q = p, Person(name: 'Ada', age: 37, tags: ['x', 'y']) = p);\
         output(Person(name: 'Bob', age: 37, tags: ['x', 'y']) <> p)",
    );
    assert_eq!(
        out,
        "Person { age: 37, name: 'Ada', tags: ['x','y'] } 'Ada' ['x','y'] 37\ntrue true\ntrue\nUnit\n"
    );
}

#[test]
fn jit_arguments_are_evaluated_in_source_order_in_both_backends() {
    let out = both_backends(
        "function trace(tag: Int): Int { output(tag); tag };\
         function f(a: Int, b: Int, c: Int): Int { a * 100 + b * 10 + c };\
         output(f(c: trace(tag: 1), a: trace(tag: 2), b: trace(tag: 3)))",
    );
    assert_eq!(out, "1\n2\n3\n231\nUnit\n");
}

#[test]
fn jit_short_circuit_skips_the_right_operand() {
    // `t` prints its argument, so the output shows which operands ran: the
    // right operand of `and` runs only after a true left one, that of `or`
    // only after a false one.
    let jit = cli(
        "function t(v: Bool): Bool { output(v); v };\
         output(t(v: false) and t(v: true)); output(t(v: true) or t(v: false));\
         output(t(v: true) and t(v: false)); output(t(v: false) or t(v: true))",
        true,
    );
    assert_eq!(jit.status, Some(0), "{}", jit.stderr);
    assert_eq!(
        jit.stdout,
        "false\nfalse\ntrue\ntrue\ntrue\nfalse\nfalse\nfalse\ntrue\ntrue\nUnit\n"
    );
}

#[test]
fn jit_shadowing_and_scoped_release_agree_with_the_interpreter() {
    let out = both_backends(
        "let x = 5; let m = { let x = 'abc'; output(x); len(x) }; output(x, m);\
         let var i = 0; let var total = 0;\
         while i < 3 { i := i + 1; let i = 'xy' + 'z'; let n = len(i); total := total + n };\
         output(total); { let x = 2.5; output(x) }; output(x)",
    );
    assert_eq!(out, "'abc'\n5 3\n9\n2.5\n5\nUnit\n");
}

#[test]
fn jit_prints_a_heap_typed_final_value_like_the_interpreter() {
    for (src, expected) in [
        ("[1, 2]", "[1,2]\n"),
        ("'done'", "'done'\n"),
        ("#{'a': 1}", "{'a':1}\n"),
        ("1..3", "1..3\n"),
    ] {
        let interp = cli(src, false);
        let jit = cli(src, true);
        assert_eq!(interp.status, Some(0), "stderr: {}", interp.stderr);
        assert_eq!(jit.status, Some(0), "stderr: {}", jit.stderr);
        assert_eq!(interp.stdout, expected);
        assert_eq!(jit.stdout, expected);
    }
}

#[test]
fn jit_outputs_function_values_like_the_interpreter() {
    let src = "let f = Lambda (x: Int): Int { x + 1 };\noutput(f, 'and', f(x: 1))";
    let interp = cli(src, false);
    let jit = cli(src, true);
    assert_eq!(interp.status, Some(0), "stderr: {}", interp.stderr);
    assert_eq!(jit.status, Some(0), "stderr: {}", jit.stderr);
    assert_eq!(interp.stdout, "<fn(Int): Int> 'and' 2\nUnit\n");
    assert_eq!(jit.stdout, interp.stdout);
}
