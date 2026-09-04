//! Runs every Lift program in `tests/*.lt` through the built `lift-lang`
//! binary in both modes (tree-walking interpreter and `--compile` JIT) and
//! checks that the two agree and that ordinary programs print what
//! `tests/expected/NAME.out` says.
//!
//! Rules (the same as `scripts/validate_compiler.sh`):
//!
//! * An ordinary program: both modes exit 0, print identical stdout, and that
//!   stdout equals `tests/expected/NAME.out`. A missing expected file is a
//!   failure; create it with `UPDATE_EXPECTED=1 scripts/validate_compiler.sh
//!   tests/NAME.lt` after checking the interpreter's output by hand.
//! * An error program (file name contains `error`): both modes exit with the
//!   same non-zero status. Status 2 (type error) and 3 (parse error) come from
//!   the shared front end, so stderr must be identical too; for status 1
//!   (runtime error) only stdout is compared, since the interpreter reports a
//!   source position and the JIT does not.
//!
//! The programs cannot be turned into one `#[test]` each without a build
//! script, so a single test iterates over the corpus and reports every
//! failure at the end. Each run is limited to [`TIMEOUT`].

use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_lift-lang");
const TIMEOUT: Duration = Duration::from_secs(20);

/// Exit codes of the `lift-lang` CLI.
const EXIT_OK: i32 = 0;
const EXIT_RUNTIME: i32 = 1;
const EXIT_TYPE: i32 = 2;
const EXIT_PARSE: i32 = 3;

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// Every `tests/*.lt` file, sorted by name.
fn corpus_files() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(corpus_dir())
        .expect("tests/ directory")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lt"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no tests/*.lt programs found");
    files
}

/// The result of running one program in one mode.
struct Run {
    /// Exit code, or `None` if the process was killed by a signal or timed out.
    code: Option<i32>,
    /// How the process ended, for messages: "exit 2", "signal 4", "timed out".
    ended: String,
    stdout: String,
    stderr: String,
}

impl Run {
    fn exited_with(&self, code: i32) -> bool {
        self.code == Some(code)
    }
}

/// Read a child's pipe to completion on its own thread, so the child never
/// blocks on a full pipe while we wait for it.
fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    })
}

/// Wait for `child` to finish, killing it after [`TIMEOUT`].
fn wait_with_timeout(child: &mut Child) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn run_mode(file: &Path, compile: bool) -> Run {
    let mut command = Command::new(BIN);
    if compile {
        command.arg("--compile");
    }
    let mut child = command
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot run {BIN}: {e}"));
    let stdout = drain(child.stdout.take().expect("stdout pipe"));
    let stderr = drain(child.stderr.take().expect("stderr pipe"));
    let status = wait_with_timeout(&mut child);
    let stdout = stdout.join().expect("stdout reader");
    let stderr = stderr.join().expect("stderr reader");
    let (code, ended) = match status {
        None => (None, format!("timed out after {}s", TIMEOUT.as_secs())),
        Some(status) => match status.code() {
            Some(code) => (Some(code), format!("exit {code}")),
            None => (None, describe_signal(status)),
        },
    };
    Run {
        code,
        ended,
        stdout,
        stderr,
    }
}

#[cfg(unix)]
fn describe_signal(status: std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match status.signal() {
        Some(signal) => format!("killed by signal {signal}"),
        None => format!("{status}"),
    }
}

#[cfg(not(unix))]
fn describe_signal(status: std::process::ExitStatus) -> String {
    format!("{status}")
}

/// Trailing newlines are not significant (the shell script's `$(...)` strips
/// them when it writes the expected files).
fn normalize(text: &str) -> &str {
    text.trim_end_matches('\n')
}

/// A short, readable description of the first difference between two texts.
fn first_difference(
    what: &str,
    left_name: &str,
    left: &str,
    right_name: &str,
    right: &str,
) -> String {
    let left_lines: Vec<&str> = left.lines().collect();
    let right_lines: Vec<&str> = right.lines().collect();
    let mut message = format!("{what} differs between {left_name} and {right_name}");
    let mismatch = left_lines
        .iter()
        .zip(right_lines.iter())
        .position(|(l, r)| l != r);
    match mismatch {
        Some(index) => {
            let _ = write!(
                message,
                "\n      line {}:\n        {left_name}: {}\n        {right_name}: {}",
                index + 1,
                left_lines[index],
                right_lines[index]
            );
        }
        None if left_lines.len() != right_lines.len() => {
            let (longer_name, longer, shorter_len) = if left_lines.len() > right_lines.len() {
                (left_name, &left_lines, right_lines.len())
            } else {
                (right_name, &right_lines, left_lines.len())
            };
            let _ = write!(
                message,
                "\n      {left_name} has {} lines, {right_name} has {}; first extra line in {longer_name} (line {}):\n        {}",
                left_lines.len(),
                right_lines.len(),
                shorter_len + 1,
                longer[shorter_len]
            );
        }
        None => {}
    }
    message
}

/// Check one ordinary program; returns the reasons it failed (empty if it passed).
fn check_program(name: &str, interp: &Run, compiled: &Run) -> Vec<String> {
    let mut reasons = Vec::new();
    if !interp.exited_with(EXIT_OK) {
        reasons.push(format!(
            "interpreter {} (expected exit 0); stderr:\n      {}",
            interp.ended,
            interp.stderr.trim_end().replace('\n', "\n      ")
        ));
    }
    if !compiled.exited_with(EXIT_OK) {
        reasons.push(format!(
            "--compile {} (expected exit 0); stderr:\n      {}",
            compiled.ended,
            compiled.stderr.trim_end().replace('\n', "\n      ")
        ));
    }
    if normalize(&interp.stdout) != normalize(&compiled.stdout) {
        reasons.push(first_difference(
            "stdout",
            "interpreter",
            normalize(&interp.stdout),
            "--compile",
            normalize(&compiled.stdout),
        ));
    }
    let expected_file = corpus_dir().join("expected").join(format!("{name}.out"));
    match fs::read_to_string(&expected_file) {
        Ok(expected) => {
            if normalize(&interp.stdout) != normalize(&expected) {
                reasons.push(first_difference(
                    "stdout",
                    "expected",
                    normalize(&expected),
                    "interpreter",
                    normalize(&interp.stdout),
                ));
            }
        }
        Err(_) => reasons.push(format!(
            "no expected output at tests/expected/{name}.out; check the interpreter's output \
             by hand, then create it with `UPDATE_EXPECTED=1 scripts/validate_compiler.sh tests/{name}.lt`"
        )),
    }
    reasons
}

/// Check one error program; returns the reasons it failed (empty if it passed).
fn check_error_program(interp: &Run, compiled: &Run) -> Vec<String> {
    let mut reasons = Vec::new();
    match interp.code {
        Some(EXIT_OK) => {
            reasons.push("interpreter exited 0 but this is an error program".to_string())
        }
        Some(EXIT_RUNTIME | EXIT_TYPE | EXIT_PARSE) => {}
        _ => reasons.push(format!(
            "interpreter {} (expected exit 1, 2 or 3)",
            interp.ended
        )),
    }
    if interp.code != compiled.code {
        reasons.push(format!(
            "exit status differs: interpreter {}, --compile {}",
            interp.ended, compiled.ended
        ));
        if !compiled.stderr.is_empty() {
            reasons.push(format!(
                "--compile stderr:\n      {}",
                compiled.stderr.trim_end().replace('\n', "\n      ")
            ));
        }
    }
    if normalize(&interp.stdout) != normalize(&compiled.stdout) {
        reasons.push(first_difference(
            "stdout",
            "interpreter",
            normalize(&interp.stdout),
            "--compile",
            normalize(&compiled.stdout),
        ));
    }
    // Front-end errors are produced by code shared between the two modes, so
    // the message must be identical too.
    if matches!(interp.code, Some(EXIT_TYPE | EXIT_PARSE))
        && interp.code == compiled.code
        && normalize(&interp.stderr) != normalize(&compiled.stderr)
    {
        reasons.push(first_difference(
            "stderr",
            "interpreter",
            normalize(&interp.stderr),
            "--compile",
            normalize(&compiled.stderr),
        ));
    }
    reasons
}

#[test]
fn corpus() {
    let files = corpus_files();
    let mut failures: Vec<String> = Vec::new();
    let mut passed = 0usize;
    for file in &files {
        let name = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("utf-8 file name");
        let interp = run_mode(file, false);
        let compiled = run_mode(file, true);
        let reasons = if name.contains("error") {
            check_error_program(&interp, &compiled)
        } else {
            check_program(name, &interp, &compiled)
        };
        if reasons.is_empty() {
            passed += 1;
        } else {
            let mut report = format!("tests/{name}.lt");
            for reason in reasons {
                let _ = write!(report, "\n    - {reason}");
            }
            failures.push(report);
        }
    }
    eprintln!("corpus: {passed} of {} programs passed", files.len());
    assert!(
        failures.is_empty(),
        "{} of {} corpus programs failed:\n\n{}\n",
        failures.len(),
        files.len(),
        failures.join("\n\n")
    );
}
