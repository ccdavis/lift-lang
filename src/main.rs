//! The `lift-lang` command line: run a program with the interpreter or the
//! JIT compiler, or start the REPL.
//!
//! Exit status: 0 on success, 1 on a runtime or compilation failure, 2 when
//! the program fails type checking, 3 when it fails to parse.

use lift_lang::compiler::JITCompiler;
use lift_lang::grammar;
use lift_lang::interpreter::write_stdout;
use lift_lang::interpreter::Interpreter;
use lift_lang::semantic::{determine_type_with_symbols, CompileError};
use lift_lang::symboltable::SymbolTable;
use lift_lang::syntax::{DataType, Expr};
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;
use std::fs;
use std::io::Write;
use std::process::ExitCode;

const EXIT_OK: u8 = 0;
const EXIT_RUNTIME: u8 = 1;
const EXIT_TYPE: u8 = 2;
const EXIT_PARSE: u8 = 3;

/// Both backends run on a thread with a large stack: the interpreter recurses
/// once per Lift call, and compiled programs recurse natively.
const STACK_SIZE: usize = 64 * 1024 * 1024;

const USAGE: &str = "\
usage: lift-lang [--compile] [FILE]

  FILE            run the program with the tree-walking interpreter
  --compile, -c   run it with the Cranelift JIT compiler instead
  --help, -h      show this help
  (no FILE)       start the interactive REPL";

#[derive(Clone, Copy)]
enum Mode {
    Interpret,
    Compile,
}

struct Options {
    mode: Mode,
    file: Option<String>,
}

enum Invocation {
    Run(Options),
    Help,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut mode = Mode::Interpret;
    let mut file = None;
    for arg in args {
        match arg.as_str() {
            "--compile" | "-c" => mode = Mode::Compile,
            "--help" | "-h" => return Ok(Invocation::Help),
            _ if arg.starts_with('-') => return Err(format!("unknown option `{arg}`\n{USAGE}")),
            _ if file.is_some() => return Err(format!("only one program file expected\n{USAGE}")),
            _ => file = Some(arg),
        }
    }
    Ok(Invocation::Run(Options { mode, file }))
}

fn main() -> ExitCode {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(Invocation::Run(options)) => options,
        Ok(Invocation::Help) => {
            write_stdout(|out| writeln!(out, "{USAGE}"));
            return ExitCode::from(EXIT_OK);
        }
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(EXIT_TYPE);
        }
    };
    let status = match options.file {
        None => run_on_large_stack(repl),
        Some(path) => {
            let code = match fs::read_to_string(&path) {
                Ok(code) => code,
                Err(e) => {
                    eprintln!("{path}: {e}");
                    return ExitCode::from(EXIT_RUNTIME);
                }
            };
            run_on_large_stack(move || match options.mode {
                Mode::Interpret => interpret_code(&code),
                Mode::Compile => compile_code(&code),
            })
        }
    };
    ExitCode::from(status)
}

/// Run `f` on a thread with [`STACK_SIZE`] of stack and return its exit status.
/// A panic inside it (an internal error) is reported and becomes status 1.
fn run_on_large_stack(f: impl FnOnce() -> u8 + Send + 'static) -> u8 {
    let thread = std::thread::Builder::new().stack_size(STACK_SIZE).spawn(f);
    match thread {
        Err(e) => {
            eprintln!("failed to start the program thread: {e}");
            EXIT_RUNTIME
        }
        Ok(handle) => match handle.join() {
            Ok(status) => status,
            Err(payload) => {
                let message = payload
                    .downcast_ref::<&'static str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("panic with a non-string payload");
                eprintln!("internal error: {message}");
                EXIT_RUNTIME
            }
        },
    }
}

/// Parse and analyze `code`, printing every error with its position. On
/// failure the exit status to use is returned.
fn front_end(code: &str) -> Result<(Expr, SymbolTable), u8> {
    let mut ast = match grammar::ProgramParser::new().parse(code) {
        Ok(ast) => ast,
        Err(e) => {
            eprintln!(
                "{}",
                CompileError::from_parse_error(&e).display_with_source(code)
            );
            return Err(EXIT_PARSE);
        }
    };
    let mut symbols = SymbolTable::new();
    if let Err(errors) = ast.prepare(&mut symbols) {
        for e in &errors {
            eprintln!("{}", e.display_with_source(code));
        }
        return Err(EXIT_TYPE);
    }
    Ok((ast, symbols))
}

fn interpret_code(code: &str) -> u8 {
    let (ast, symbols) = match front_end(code) {
        Ok(ready) => ready,
        Err(status) => return status,
    };
    match ast.interpret(&symbols) {
        Ok(result) => {
            write_stdout(|out| writeln!(out, "{result}"));
            EXIT_OK
        }
        Err(e) => {
            eprintln!("{}", e.display_with_source(code));
            EXIT_RUNTIME
        }
    }
}

fn compile_code(code: &str) -> u8 {
    let (ast, symbols) = match front_end(code) {
        Ok(ready) => ready,
        Err(status) => return status,
    };
    // The type of the program's final expression decides how its value is
    // shown, to match what the interpreter prints.
    let result_type = determine_type_with_symbols(&ast, &symbols, 0).unwrap_or(DataType::Unsolved);
    let mut jit = match JITCompiler::new() {
        Ok(jit) => jit,
        Err(e) => {
            eprintln!("Compilation error: {e}");
            return EXIT_RUNTIME;
        }
    };
    let result = match jit.compile_and_run(&ast, &symbols) {
        Ok(result) => result,
        Err(e) => {
            eprintln!("{}", e.display_with_source(code));
            return EXIT_RUNTIME;
        }
    };
    let shown = match result_type {
        DataType::Int => result.to_string(),
        DataType::Flt => f64::from_bits(result as u64).to_string(),
        DataType::Bool => (if result != 0 { "true" } else { "false" }).to_string(),
        DataType::Unsolved | DataType::Unit => "Unit".to_string(),
        // Heap values print themselves through the runtime's output functions.
        _ => return EXIT_OK,
    };
    write_stdout(|out| writeln!(out, "{shown}"));
    EXIT_OK
}

/// Where the REPL keeps its command history: next to the user's other
/// dotfiles, never in the current directory.
fn history_path() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".lift_history"))
}

fn repl() -> u8 {
    // Each REPL statement is analysed as a one-statement program, so type
    // definitions are registered the same way they are in a file.
    let parser = grammar::ProgramParser::new();
    let mut symbols = SymbolTable::new();
    // One interpreter for the session, so earlier statements' variables and
    // functions stay defined.
    let mut interpreter = Interpreter::new();
    let mut editor = match DefaultEditor::new() {
        Ok(editor) => editor,
        Err(e) => {
            eprintln!("cannot start the line editor: {e}");
            return EXIT_RUNTIME;
        }
    };
    let history = history_path();
    if let Some(path) = &history {
        let _ = editor.load_history(path);
    }

    let mut count = 0;
    'statements: loop {
        let mut buffer = String::new();
        let mut prompt = format!("{count} ==> ");
        loop {
            let line = match editor.readline(&prompt) {
                Ok(line) => line,
                Err(ReadlineError::Interrupted) | Err(ReadlineError::Eof) => break 'statements,
                Err(e) => {
                    eprintln!("{e}");
                    continue 'statements;
                }
            };
            // A trailing backslash continues the statement on the next line.
            match line.trim_end().strip_suffix('\\') {
                Some(head) => {
                    buffer.push_str(head);
                    buffer.push('\n');
                    prompt = ">> ".to_string();
                    continue;
                }
                None => buffer.push_str(&line),
            }
            if buffer.trim().is_empty() {
                continue 'statements;
            }

            let mut ast = match parser.parse(&buffer) {
                Ok(ast) => ast,
                Err(lalrpop_util::ParseError::UnrecognizedEof { .. }) => {
                    // The statement is not finished yet: keep reading.
                    buffer.push('\n');
                    prompt = ">> ".to_string();
                    continue;
                }
                Err(e) => {
                    eprintln!(
                        "{}",
                        CompileError::from_parse_error(&e).display_with_source(&buffer)
                    );
                    continue 'statements;
                }
            };
            let _ = editor.add_history_entry(buffer.as_str());

            // A statement that fails analysis must leave no trace of itself
            // behind, or the next attempt to define the same name fails too.
            let checkpoint = symbols.checkpoint();
            if let Err(errors) = ast.prepare(&mut symbols) {
                symbols.rollback(checkpoint);
                for e in &errors {
                    eprintln!("{}", e.display_with_source(&buffer));
                }
                continue 'statements;
            }
            match interpreter.run(&ast, &symbols) {
                Ok(result) => write_stdout(|out| writeln!(out, "=> {result}")),
                Err(e) => eprintln!("{}", e.display_with_source(&buffer)),
            }
            count += 1;
            continue 'statements;
        }
    }
    if let Some(path) = &history {
        let _ = editor.save_history(path);
    }
    EXIT_OK
}
