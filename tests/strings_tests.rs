//! Tests for the string and collection semantics pinned in docs/SEMANTICS.md:
//! strings stored without quotes, escapes, character-based `len`/`substring`,
//! the `substring`/`slice`/`split` error cases, structural equality of lists,
//! maps and ranges, and map ordering by key value.
//!
//! The in-process tests drive the interpreter. The `cli_*` tests run the
//! built `lift-lang` binary under both backends, which is the only way to
//! observe the JIT runtime's errors (they terminate the process) and the
//! exact text `output` prints.

use lift_lang::grammar;
use lift_lang::symboltable::SymbolTable;
use lift_lang::syntax::*;
use std::process::Command;

fn run(src: &str) -> Result<Expr, String> {
    let parser = grammar::ProgramParser::new();
    let mut ast = parser.parse(src).map_err(|e| format!("Parse error: {e}"))?;
    let mut symbols = SymbolTable::new();
    if let Err(errors) = ast.prepare(&mut symbols) {
        return Err(errors
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n"));
    }
    ast.interpret(&mut symbols, 0).map_err(|e| e.to_string())
}

fn eval(src: &str) -> Expr {
    run(src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

fn eval_str(src: &str) -> String {
    match eval(src) {
        Expr::Literal {
            value: LiteralData::Str(s),
            ..
        }
        | Expr::RuntimeData(LiteralData::Str(s)) => s.to_string(),
        other => panic!("{src}: expected a string, got {other:?}"),
    }
}

fn eval_int(src: &str) -> i64 {
    match eval(src) {
        Expr::Literal {
            value: LiteralData::Int(i),
            ..
        }
        | Expr::RuntimeData(LiteralData::Int(i)) => i,
        other => panic!("{src}: expected an int, got {other:?}"),
    }
}

fn eval_bool(src: &str) -> bool {
    match eval(src) {
        Expr::Literal {
            value: LiteralData::Bool(b),
            ..
        }
        | Expr::RuntimeData(LiteralData::Bool(b)) => b,
        other => panic!("{src}: expected a bool, got {other:?}"),
    }
}

fn eval_display(src: &str) -> String {
    eval(src).to_string()
}

fn eval_err(src: &str) -> String {
    match run(src) {
        Err(e) => e,
        Ok(v) => panic!("{src}: expected an error, got {v:?}"),
    }
}

// ----- Escapes ---------------------------------------------------------------

#[test]
fn string_literals_are_stored_without_quotes() {
    assert_eq!(eval_str("'abc'"), "abc");
    assert_eq!(eval_str("''"), "");
    // Display (what `output` prints) adds the quotes back.
    assert_eq!(eval_display("'abc'"), "'abc'");
}

#[test]
fn string_escapes() {
    assert_eq!(eval_str(r"'it\'s'"), "it's");
    assert_eq!(eval_str(r"'a\\b'"), "a\\b");
    assert_eq!(eval_str(r"'x\ty'"), "x\ty");
    assert_eq!(eval_str(r"'l1\nl2'"), "l1\nl2");
    assert_eq!(eval_str(r"'\'\\\n\t'"), "'\\\n\t");
    assert_eq!(eval_display(r"'it\'s'"), "'it's'");
    assert_eq!(eval_int(r"len('it\'s')"), 4);
}

#[test]
fn unknown_escape_is_a_parse_error() {
    let err = eval_err(r"'bad \q escape'");
    assert!(err.contains("unknown escape sequence"), "{err}");
    let err = eval_err(r"'trailing \'");
    assert!(
        err.contains("unknown escape sequence") || err.contains("Parse error"),
        "{err}"
    );
}

// ----- Character semantics ---------------------------------------------------

#[test]
fn len_counts_characters() {
    assert_eq!(eval_int("len('héllo')"), 5);
    assert_eq!(eval_int("len('日本語')"), 3);
    assert_eq!(eval_int("len('')"), 0);
    assert_eq!(eval_int("len('hi' + ' there')"), 8);
}

#[test]
fn substring_uses_character_indices() {
    assert_eq!(eval_str("'héllo'.substring(start: 1, end: 3)"), "él");
    assert_eq!(eval_str("'héllo'.substring(start: 0, end: 5)"), "héllo");
    assert_eq!(eval_str("'héllo'.substring(start: 5, end: 5)"), "");
    assert_eq!(eval_str("'héllo'.substring(start: 2, end: 2)"), "");
}

#[test]
fn substring_out_of_range_is_a_runtime_error() {
    let err = eval_err("'héllo'.substring(start: 3, end: 1)");
    assert!(
        err.contains("substring indices out of range: start=3, end=1, length=5"),
        "{err}"
    );
    assert!(eval_err("'héllo'.substring(start: 0, end: 6)").contains("out of range"));
    assert!(eval_err("'héllo'.substring(start: -1, end: 2)").contains("out of range"));
}

#[test]
fn slice_out_of_range_is_a_runtime_error() {
    assert_eq!(eval_display("[1, 2, 3].slice(start: 1, end: 3)"), "[2,3]");
    assert_eq!(eval_display("[1, 2, 3].slice(start: 3, end: 3)"), "[]");
    let err = eval_err("[1, 2, 3].slice(start: 2, end: 5)");
    assert!(
        err.contains("slice indices out of range: start=2, end=5, length=3"),
        "{err}"
    );
    assert!(eval_err("[1, 2, 3].slice(start: 2, end: 1)").contains("out of range"));
}

#[test]
fn split_with_empty_delimiter_is_a_runtime_error() {
    assert_eq!(
        eval_display("'a,b,,c'.split(delimiter: ',')"),
        "['a','b','','c']"
    );
    let err = eval_err("'abc'.split(delimiter: '')");
    assert!(err.contains("split() delimiter must not be empty"), "{err}");
}

#[test]
fn upper_and_lower_use_unicode_case_mapping() {
    assert_eq!(eval_str("'héllo'.upper()"), "HÉLLO");
    assert_eq!(eval_str("'straße'.upper()"), "STRASSE");
    assert_eq!(eval_str("'ÄÖ'.lower()"), "äö");
}

#[test]
fn string_methods_work_on_bare_content() {
    assert_eq!(
        eval_str("'hello world'.replace(old: 'l', new: 'LL')"),
        "heLLLLo worLLd"
    );
    assert_eq!(eval_str("'  pad  '.trim()"), "pad");
    assert_eq!(eval_str("['x', 'y'].join(separator: '-')"), "x-y");
    assert!(eval_bool("'hello'.contains(substring: 'ell')"));
    assert!(eval_bool("'hello'.starts_with(prefix: 'he')"));
    assert!(eval_bool("'hello'.ends_with(suffix: 'lo')"));
    assert!(eval_bool("''.is_empty()"));
    assert!(!eval_bool("'x'.is_empty()"));
    assert_eq!(eval_str("'ab' + 'c'"), "abc");
}

// ----- Structural equality ---------------------------------------------------

#[test]
fn string_equality_compares_content() {
    assert!(eval_bool("'abc' = 'abc'"));
    assert!(eval_bool("'ab' + 'c' = 'abc'"));
    assert!(eval_bool("'abc' <> 'abd'"));
    assert!(eval_bool("let a = 'x' + 'y'; let b = 'xy'; a = b"));
}

#[test]
fn list_equality_is_structural() {
    assert!(eval_bool("[1, 2] = [1, 2]"));
    assert!(eval_bool("[1, 2] <> [1, 3]"));
    assert!(eval_bool("[1, 2] <> [1, 2, 3]"));
    assert!(eval_bool("[[1], [2]] = [[1], [2]]"));
    assert!(eval_bool("['a', 'b'] = ['a', 'b']"));
    assert!(eval_bool("let a = [1, 2]; let b = [1, 2]; a = b"));
    assert!(eval_bool("let a = [1, 2]; a = [1, 2]"));
    assert!(eval_bool("let a = [1, 2]; [1, 2, 3] <> a"));
}

#[test]
fn map_equality_is_structural() {
    assert!(eval_bool("#{'a': 1} = #{'a': 1}"));
    assert!(eval_bool("#{'a': 1} <> #{'a': 2}"));
    assert!(eval_bool("#{'a': 1} <> #{'b': 1}"));
    assert!(eval_bool("#{1: 'x', 2: 'y'} = #{2: 'y', 1: 'x'}"));
    assert!(eval_bool("let m = #{'a': [1]}; let n = #{'a': [1]}; m = n"));
}

#[test]
fn range_equality_is_structural() {
    assert!(eval_bool("(1..5) = (1..5)"));
    assert!(eval_bool("(1..5) <> (1..6)"));
    assert!(eval_bool("let r = 1..5; let s = 1..5; r = s"));
}

#[test]
fn numeric_equality_mixes_int_and_flt() {
    assert!(eval_bool("1 = 1.0"));
    assert!(eval_bool("1.5 <> 1"));
    assert!(eval_bool("0.1 + 0.2 <> 0.3"));
    assert!(eval_bool("let x = 2; let y = 2.0; x = y"));
}

#[test]
fn list_contains_is_structural() {
    assert!(eval_bool("[[1], [2]].contains(item: [2])"));
    assert!(!eval_bool("[[1], [2]].contains(item: [3])"));
    assert!(eval_bool("['a', 'b'].contains(item: 'b')"));
    assert!(eval_bool("[1.5, 2.5].contains(item: 2.5)"));
}

// ----- Map ordering ----------------------------------------------------------

#[test]
fn maps_display_in_key_order() {
    assert_eq!(
        eval_display("#{2: 'a', 10: 'b', 1: 'c'}"),
        "{1:'c',2:'a',10:'b'}"
    );
    assert_eq!(eval_display("#{'b': 1, 'a': 2}"), "{'a':2,'b':1}");
    assert_eq!(eval_display("#{true: 1, false: 0}"), "{false:0,true:1}");
}

#[test]
fn map_keys_and_values_are_in_key_order() {
    assert_eq!(
        eval_display("#{2: 'a', 10: 'b', 1: 'c'}.keys()"),
        "[1,2,10]"
    );
    assert_eq!(
        eval_display("#{2: 'a', 10: 'b', 1: 'c'}.values()"),
        "['c','a','b']"
    );
    assert_eq!(eval_display("#{'b': 1, 'a': 2}.keys()"), "['a','b']");
    assert_eq!(eval_display("#{'b': 1, 'a': 2}.values()"), "[2,1]");
}

#[test]
fn map_lookup_by_string_content() {
    assert_eq!(eval_int("let m = #{'b': 1, 'a': 2}; m['a'] + m['b']"), 3);
    assert_eq!(eval_int("let m = #{'ab': 7}; m['a' + 'b']"), 7);
    assert!(eval_bool("#{'ab': 7}.contains_key(key: 'a' + 'b')"));
}

#[test]
fn missing_key_error_renders_the_key_as_a_value() {
    let err = eval_err("let m = #{'a': 1}; m['zz']");
    assert!(err.contains("Key 'zz' not found in map"), "{err}");
    let err = eval_err("let m = #{1: 'a'}; m[3]");
    assert!(err.contains("Key 3 not found in map"), "{err}");
}

// ----- Both backends through the CLI -----------------------------------------

struct CliRun {
    stdout: String,
    stderr: String,
    status: Option<i32>,
}

fn cli(src: &str, compile: bool) -> CliRun {
    let dir = std::env::temp_dir().join(format!(
        "lift-strings-tests-{}-{}",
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

/// Run under both backends and assert they print the same stdout.
fn both_backends(src: &str) -> String {
    let interp = cli(src, false);
    let jit = cli(src, true);
    assert_eq!(interp.stdout, jit.stdout, "backends disagree on {src}");
    interp.stdout
}

#[test]
fn cli_output_prints_strings_in_quotes_in_both_backends() {
    let out = both_backends("output('hi', 'it\\'s', 'a\\\\b', ['x', 'y'], #{'k': 'v'})");
    assert!(
        out.starts_with("'hi' 'it's' 'a\\b' ['x','y'] {'k':'v'} \n"),
        "{out}"
    );
}

#[test]
fn cli_character_semantics_agree_in_both_backends() {
    let out = both_backends(
        "let h = 'héllo'; output(len(h), h.substring(start: 1, end: 3), h.upper(), 'ÄÖ'.lower())",
    );
    assert!(out.starts_with("5 'él' 'HÉLLO' 'äö' \n"), "{out}");
}

#[test]
fn cli_maps_are_ordered_by_key_in_both_backends() {
    let out = both_backends(
        "let m = #{2: 'a', 10: 'b', 1: 'c'}; output(m, m.keys(), m.values(), #{'b': 1, 'a': 2})",
    );
    assert!(
        out.starts_with("{1:'c',2:'a',10:'b'} [1,2,10] ['c','a','b'] {'a':2,'b':1} \n"),
        "{out}"
    );
}

#[test]
fn cli_string_equality_agrees_in_both_backends() {
    let out = both_backends("output('abc' = 'abc', 'ab' + 'c' = 'abc', 'abc' <> 'abd', 'a' = 'b')");
    assert!(out.starts_with("true true true false \n"), "{out}");
}

#[test]
fn cli_split_and_join_agree_in_both_backends() {
    let out =
        both_backends("output('a,b,,c'.split(delimiter: ','), ['x', 'y'].join(separator: '-'))");
    assert!(out.starts_with("['a','b','','c'] 'x-y' \n"), "{out}");
}

/// JIT runtime errors terminate the process with status 1 after flushing
/// whatever the program printed; the message matches the interpreter's.
fn assert_jit_runtime_error(src: &str, message: &str) {
    let jit = cli(src, true);
    assert_eq!(jit.status, Some(1), "jit status for {src}: {}", jit.stderr);
    assert!(
        jit.stderr.contains(message),
        "jit stderr for {src}: {}",
        jit.stderr
    );
    assert!(
        jit.stdout.starts_with("'before' \n"),
        "output before the error must be flushed: {:?}",
        jit.stdout
    );
    let interp = cli(src, false);
    assert!(
        interp.stderr.contains(message),
        "interp stderr for {src}: {}",
        interp.stderr
    );
}

#[test]
fn cli_substring_out_of_range() {
    assert_jit_runtime_error(
        "output('before'); output('héllo'.substring(start: 3, end: 1))",
        "substring indices out of range: start=3, end=1, length=5",
    );
}

#[test]
fn cli_slice_out_of_range() {
    assert_jit_runtime_error(
        "output('before'); output([1, 2, 3].slice(start: 2, end: 5))",
        "slice indices out of range: start=2, end=5, length=3",
    );
}

#[test]
fn cli_split_empty_delimiter() {
    assert_jit_runtime_error(
        "output('before'); output('abc'.split(delimiter: ''))",
        "split() delimiter must not be empty",
    );
}

#[test]
fn cli_missing_map_key() {
    assert_jit_runtime_error(
        "output('before'); let m = #{'a': 1}; output(m['zz'])",
        "Key 'zz' not found in map",
    );
}

#[test]
fn cli_list_index_out_of_bounds() {
    assert_jit_runtime_error(
        "output('before'); let xs = [1, 2, 3]; output(xs[10])",
        "Index 10 out of bounds for list of length 3",
    );
}

#[test]
fn cli_unknown_escape_is_a_parse_error_in_both_backends() {
    for compile in [false, true] {
        let run = cli("output('bad \\q escape')", compile);
        assert_eq!(run.status, Some(3), "{}", run.stderr);
        assert!(
            run.stderr.contains("unknown escape sequence"),
            "{}",
            run.stderr
        );
    }
}
