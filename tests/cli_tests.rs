//! The `lift-lang` command line: options, exit codes, and the REPL driven
//! through a pipe.

use std::io::Write;
use std::process::{Command, Stdio};

fn lift() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lift-lang"))
}

fn run_repl(input: &str) -> (String, String, i32) {
    let mut child = lift()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lift-lang");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

#[test]
fn help_exits_zero_and_prints_usage() {
    let out = lift().arg("--help").output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("usage: lift-lang"));
}

#[test]
fn unknown_option_and_missing_file_are_reported() {
    let out = lift().arg("--bogus").output().expect("run");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown option"));

    let out = lift().arg("/nonexistent/program.lt").output().expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("/nonexistent/program.lt"));
}

#[test]
fn repl_keeps_types_variables_and_functions_between_statements() {
    let (stdout, stderr, status) = run_repl(
        "type Age = Int\nlet a: Age = 3\nfunction twice(n: Int): Int { n * 2 }\ntwice(n: a)\n",
    );
    assert_eq!(status, 0, "stderr: {stderr}");
    assert!(stderr.trim().is_empty(), "stderr: {stderr}");
    assert!(stdout.contains("=> 6"), "stdout: {stdout}");
}

#[test]
fn repl_rolls_back_a_statement_that_fails_analysis() {
    let (stdout, stderr, _) = run_repl("let x: Int = 'a'\nlet x = 1\nx\n");
    assert!(
        stderr.contains("type annotation mismatch"),
        "stderr: {stderr}"
    );
    assert!(!stderr.contains("already defined"), "stderr: {stderr}");
    assert!(stdout.contains("=> 1"), "stdout: {stdout}");
}
