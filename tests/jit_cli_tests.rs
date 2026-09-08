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
fn sets_and_static_integer_constraints() {
    let src = "
        type Working = Int in (5..50 difference 10..20);
        type Small = Int in (5..9);
        let a: Working = 5 + 2;
        let b: Small = 8;
        let wide: Working = b;
        function accept(x: Working): Working { x };
        type Item = struct(id: Working);
        let item = Item(id: 21);
        let selected: Set of Working = set [5, 8, 21];
        function allowed(x: Int): Bool { x in selected };
        let all = Working union 100..102;
        output(a, wide, accept(x: 6), item.id);
        output(allowed(x: 8), allowed(x: 15), 0 not in selected);
        output(all intersection 1..9, 5..9 subset all);
        output(set [3,1,3] = set [1,3], len(5..50));
        output('x' in set ['x','y'], true in set [false,true]);
        output(2 in [1,2], 2.5 in [2.5], 'x' in #{'x': 3});
        let empty: Set of Str = set [];
        let empty_list: List of Str = [];
        output(empty = set empty_list, len(empty));
        function keep(s: Set of Working): Set of Working { s };
        output(keep(s: selected) = selected);
        let nested = [set [1,2], set [3]];
        output(nested);
    ";
    let out = both_backends(src);
    assert!(out.starts_with("7 8 6 21\ntrue false true\nset [5..9] true\ntrue 46\ntrue true\ntrue true true\ntrue 0\ntrue\n[set [1..2],set [3]]\n"), "{out}");
}

#[test]
fn constrained_integer_boundaries_reject_unproved_values() {
    let cases = [
        "let x: D = 10",
        "let var x: D = 1; x := 10",
        "function f(x: D): D { x }; output(f(x: 10))",
        "function f(): D { 10 }",
        "type P = struct(x: D); let p = P(x: 10)",
        "type P = struct(x: D); let var p = P(x: 1); p.x := 10",
        "let xs: List of D = [1,10]",
        "let xs: Set of D = set [1,10]",
        "let m: Map of Str to D = #{'x': 10}",
        "function f(x: Int): D { x }",
        "let var n = 1; n := 10; let x: D = n",
        "function f(x: D): Int { x }; let g: Fn(x: Int): Int = f",
        "let a: D = 1; let b: D = 9; let c: D = a + b",
    ];
    for body in cases {
        let src = format!("type D = Int in (1..9); {body}");
        for compile in [false, true] {
            let out = cli(&src, compile);
            assert_eq!(
                out.status,
                Some(2),
                "accepted {src}: {} {}",
                out.stdout,
                out.stderr
            );
        }
    }
}

#[test]
fn static_constraints_prove_constants_subsets_and_arithmetic() {
    let out = both_backends("type D = Int in (1..9); type Tiny = Int in (1..3); let n = 2; let x: D = n; function f(x: Tiny): D { x + 2 }; function g(): D { let n = 4; n }; output(x, f(x: 3), g()); let xs: List of D = [1,2,9]; output(xs[2]); let m: Map of Str to D = #{'a': 2}; output(m['a'])");
    assert!(out.starts_with("2 5 4\n9\n2\n"), "{out}");
}

#[test]
fn integer_set_extremes_do_not_expand_or_wrap() {
    let out = both_backends("let lo = -9223372036854775807 - 1; let hi = 9223372036854775807; let all = lo..hi union 5..9; output(lo in all, hi in all, all difference lo..hi, len(all difference (lo+1)..(hi-1))); output(9..1 subset all, len(9..1))");
    assert!(out.starts_with("true true set [] 2\ntrue 0\n"), "{out}");
}

#[test]
fn membership_guards_supply_static_narrowing_proofs() {
    let src = "type D = Int in (1..9); function take(x: D): D { x }; function clip(x: Int): D { if x in D { take(x: x) } else { 1 } }; function other(x: Int): D { if x not in D { 1 } else { take(x: x) } }; function use_subset(x: Int, s: Set of D): Int { if x in s { take(x: x) } else { 0 } }; output(clip(x: 8), clip(x: 10), other(x: 8), use_subset(x: 3, s: set [3])); function free(x: Int): Int { if x in D { let y: D = x; y } else { x } }; output(free(x: 100))";
    assert!(both_backends(src).starts_with("8 1 8 3\n100\n"));
    for body in [
        "let var x = 1; if x in D { x := 10; let y: D = x }",
        "function f(x: Int): D { if x in D { output(x) }; x }",
        "function f(x: Int, s: Set of D): D { if x not in s { x } else { 1 } }",
    ] {
        let out = cli(&format!("type D = Int in (1..9); {body}"), false);
        assert_eq!(out.status, Some(2), "{body}: {}", out.stderr);
    }
}

#[test]
fn immutable_builders_iteration_and_expression_calls() {
    let src = "
        type D = Int in (1..9);
        let var xs: List of D = [];
        for x in 1..3 { xs := xs.append(item: x) };
        output(xs, xs.updated(index: 1, item: 9), xs.concat(other: [4,5]));
        let var m: Map of Str to D = #{};
        for n in xs { m := m.with(key: 'key', value: n) };
        output(m, m.without(key: 'missing'), m.without(key: 'key'));
        for key in m { output(key) };
        let var sum = 0;
        for n in (set [1,3] union 5..6) { sum := sum + n };
        output(sum);
        for s in set ['b','a'] { output(s) };
        for b in set [true,false] { output(b) };
        for n in 9223372036854775806..9223372036854775807 { output(n) };
        for n in 9..1 { output('bad') };
        let var fns: List of Fn(): Int = [];
        for n in 1..3 { fns := fns.append(item: Lambda(): Int { n }) };
        output(fns[0](), fns[1](), fns[2]());
        function maker(n: Int): Fn(value: Int): Int { Lambda(value: Int): Int { value+n } };
        output(maker(n: 3)(value: 4));
        let ss = ['a','b']; let ss2 = ss.append(item: 'c').updated(index: 0, item: 'z');
        output(ss, ss2);
        let ms = #{'a': set [1]}; output(ms.with(key: 'a', value: set [2]), ms);
    ";
    let out = both_backends(src);
    assert!(out.contains("[1,2,3] [1,9,3] [1,2,3,4,5]\n"), "{out}");
    assert!(
        out.contains(
            "15\n'a'\n'b'\nfalse\ntrue\n9223372036854775806\n9223372036854775807\n1 2 3\n7\n"
        ),
        "{out}"
    );
    assert!(out.contains("['a','b'] ['z','b','c']\n"), "{out}");
    for body in [
        "let xs: List of D = [1]; output(xs.append(item: 10))",
        "let xs: List of D = [1]; output(xs.updated(index: 0, item: 10))",
        "let m: Map of Str to D = #{}; output(m.with(key: 'x', value: 10))",
        "for x in 1..3 { x := 5 }",
    ] {
        let out = cli(&format!("type D = Int in (1..9); {body}"), false);
        assert_eq!(out.status, Some(2), "accepted {body}: {}", out.stderr);
    }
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
         function twice(f: Fn(value: Int): Unit, x: Int): Unit { f(value: x); f(value: x) };\
         say(x: 1); twice(f: Lambda (value: Int): Unit { output('n', value) }, x: 2);\
         let show: Fn(value: Str): Unit = Lambda (value: Str): Unit { output(value) }; show(value: 'done')",
    );
    assert_eq!(out, "'say' 1\n'n' 2\n'n' 2\n'done'\nUnit\n");
}

#[test]
fn indirect_arguments_evaluate_in_source_order_then_bind_by_label() {
    let out = both_backends(
        "function trace(tag: Int): Int { output(tag); tag };\
         let sub: Fn(left: Int, right: Int): Int =\
             Lambda(left: Int, right: Int): Int { left - right };\
         output(sub(right: trace(tag: 1), left: trace(tag: 2)))",
    );
    assert_eq!(out, "1\n2\n1\nUnit\n");
}

#[test]
fn labeled_function_aliases_survive_collections_and_expression_calls() {
    let out = both_backends(
        "type Operation = Fn(left: Int, right: Int): Int;\
         let sub: Operation = Lambda(left: Int, right: Int): Int { left - right };\
         let handlers: List of Operation = [sub];\
         function maker(): Operation {\
             Lambda(left: Int, right: Int): Int { left + right }\
         };\
         output(handlers[0](right: 1, left: 5));\
         output(maker()(right: 2, left: 8))",
    );
    assert_eq!(out, "4\n10\nUnit\n");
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
    assert_eq!(interp.stdout, "<fn(x: Int): Int> 'and' 2\nUnit\n");
    assert_eq!(jit.stdout, interp.stdout);
}

#[test]
fn payload_enums_and_exhaustive_match_agree_between_backends() {
    let src = "
        type Result = enum(Ok(value: Int), Error(message: Str));
        type R = Result;
        function describe(result: Result): Str {
            match result {
                Ok(value) => 'ok',
                Error(message) => message
            }
        };
        function Result.is_ok(): Bool {
            match self { Ok(value) => true, Error(message) => false }
        };
        let ok = Result.Ok(value: 42);
        let bad = Result.Error(message: 'broken');
        let alias: R = R.Ok(value: 42);
        output(match ok { Ok(n) => n + 1, Error(reason) => 0 });
        output(describe(result: ok), describe(result: bad));
        output(ok = Result.Ok(value: 42), ok <> bad);
        output(ok.is_ok(), bad.is_ok(), alias = ok)
    ";
    assert_eq!(
        both_backends(src),
        "43\n'ok' 'broken'\ntrue true\ntrue false true\nUnit\n"
    );
}

#[test]
fn enum_match_is_checked_exactly_and_exhaustively() {
    let prefix = "type Option = enum(Some(value: Int), None());";
    for (body, message) in [
        (
            "let x = Option.Some(value: 1); match x { Some(v) => v }",
            "non-exhaustive match",
        ),
        (
            "let x = Option.None(); match x { Some(v) => v, Some(w) => w, None() => 0 }",
            "matched more than once",
        ),
        (
            "let x = Option.None(); match x { Some() => 1, None() => 0 }",
            "carries 1 field",
        ),
        ("Option.Some(value: 'wrong')", "type mismatch for field"),
    ] {
        let run = cli(&format!("{prefix}{body}"), false);
        assert_eq!(run.status, Some(2), "accepted {body}");
        assert!(run.stderr.contains(message), "{}", run.stderr);
    }
}
