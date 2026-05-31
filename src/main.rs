mod compile_types;
mod compiler;
mod cranelift;
mod interpreter;
mod runtime;
mod semantic; // Modular semantic analysis
mod symboltable;
mod syntax;

use lalrpop_util::{lalrpop_mod, ParseError};
use std::error;
use std::fs;
use symboltable::SymbolTable;

use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;

lalrpop_mod!(pub grammar); // synthesized by LALRPOP

/// Convert a byte offset into 1-based (line, column) for human-readable error
/// output. Columns count Unicode scalar values, not bytes.
fn offset_to_line_col(src: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for (i, ch) in src.char_indices() {
        if i >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Render a semantic error with a line/column derived from its source span.
fn format_compile_error(e: &semantic::CompileError, src: &str) -> String {
    let span = e.span();
    let (line, col) = offset_to_line_col(src, span.start());
    format!(
        "{}: line {line}, col {col}: {}",
        e.kind().name(),
        e.message()
    )
}

pub fn repl() {
    let mut quit = false;
    let parser = grammar::ProgramPartExprParser::new();
    let mut symbols = SymbolTable::new();

    let mut rl = DefaultEditor::new().unwrap();

    //rl.bind_sequence(KeyEvent::alt('n'), Cmd::HistorySearchForward);
    //rl.bind_sequence(KeyEvent::alt('p'), Cmd::HistorySearchBackward);

    if rl.load_history("history.txt").is_err() {
        println!("No previous history.");
    }

    let mut count = 0;
    loop {
        let mut buffer: String = "".to_string();
        let mut prompt = format!("{count} ==> ");
        loop {
            let readline = rl.readline(&prompt);
            match readline {
                Ok(ref line) => {
                    if let Some(continuation_line) = line.trim_end().strip_suffix('\\') {
                        buffer.push_str(continuation_line);
                        prompt = ">>".to_string();
                        continue;
                    } else {
                        buffer.push_str(line);
                    }

                    match parser.parse(&buffer) {
                        Ok(mut ast) => {
                            let _ = rl.add_history_entry(buffer.as_str());

                            count += 1;
                            if let Err(errors) = ast.prepare(&mut symbols) {
                                for e in errors {
                                    eprintln!("{}", format_compile_error(&e, &buffer));
                                }
                                println!();
                                buffer.clear();
                                break; // Exit the inner loop after error
                            } else {
                                match ast.interpret(&mut symbols, 0) {
                                    Err(interpreter_error) => eprintln!("{}", interpreter_error),
                                    Ok(res) => println!("=> '{}'", &res),
                                }
                                buffer.clear();
                                break; // Exit the inner loop after successful execution
                            }
                        }
                        Err(ref parse_error) => match parse_error {
                            ParseError::UnrecognizedEof {
                                location: _,
                                expected: _,
                            } => {
                                buffer.push('\n');
                                prompt = ">>".to_string();
                            }
                            _ => {
                                eprintln!("ERROR: {}", parse_error);
                                buffer.clear();
                                break; // Exit the inner loop after parse error
                            }
                        },
                    } //  match parse
                } // loop
                Err(ReadlineError::Interrupted) => {
                    println!("CTRL-C");
                    quit = true;
                    break;
                }
                Err(ReadlineError::Eof) => {
                    println!("CTRL-D");
                    quit = true;
                    break;
                }
                Err(err) => {
                    println!("Error: {:?}", err);
                    // Don't quit on general errors, just break from inner loop
                    break;
                }
            } // match
        } // loop
        if quit {
            break;
        }
    } // loop
    let _ = rl.save_history("history.txt");
}

fn interpret_code(code: &str) -> Result<(), Box<dyn error::Error>> {
    let parser = grammar::ProgramParser::new();
    let mut ast = match parser.parse(code) {
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(3);
        }
        Ok(parsed_ast) => parsed_ast,
    };

    let mut symbols = SymbolTable::new();
    if let Err(ref errors) = ast.prepare(&mut symbols) {
        for e in errors {
            eprintln!("{}", format_compile_error(e, code));
        }
        std::process::exit(2);
    }

    let res = ast.interpret(&mut symbols, 0)?;
    println!("{}", res);
    Ok(())
}

fn compile_code(code: &str) -> Result<(), Box<dyn error::Error>> {
    use semantic::determine_type_with_symbols;
    use syntax::DataType;

    let parser = grammar::ProgramParser::new();
    let mut ast = match parser.parse(code) {
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(3);
        }
        Ok(parsed_ast) => parsed_ast,
    };

    let mut symbols = SymbolTable::new();
    if let Err(ref errors) = ast.prepare(&mut symbols) {
        for e in errors {
            eprintln!("{}", format_compile_error(e, code));
        }
        std::process::exit(2);
    }

    // Get the expression type before compilation
    let expr_type = determine_type_with_symbols(&ast, &symbols, 0).unwrap_or(DataType::Unsolved);

    // Compile and run
    let mut jit = compiler::JITCompiler::new()?;
    let result = jit.compile_and_run(&ast, &symbols)?;

    // Format output to match interpreter
    match expr_type {
        DataType::Unsolved => println!("Unit"),
        DataType::Int => println!("{}", result),
        DataType::Flt => {
            let float_val = f64::from_bits(result as u64);
            println!("{}", float_val);
        }
        DataType::Bool => {
            println!("{}", if result != 0 { "true" } else { "false" });
        }
        _ => {
            // For complex types (Str, List, Map, Range), the result is a pointer
            // These types should have already been output by lift_output_* functions
            // So we print nothing (they handle their own output)
        }
    }
    Ok(())
}

fn main() {
    let args = std::env::args().collect::<Vec<String>>();

    // Check for flags
    let use_compiler = args.iter().any(|arg| arg == "--compile" || arg == "-c");

    if args.len() < 2 || (args.len() == 2 && use_compiler) {
        repl();
    } else {
        // Find the program file (skip flags)
        let program_file = args
            .iter()
            .skip(1)
            .find(|arg| !arg.starts_with('-'))
            .expect("No program file specified");

        let code = fs::read_to_string(program_file)
            .unwrap_or_else(|_| panic!("File at {} unreadable.", program_file));

        if use_compiler {
            if let Err(e) = compile_code(&code) {
                eprintln!("Compilation error: {}", e);
            }
        } else {
            // Run interpreter in a thread with a larger stack to support deep recursion
            // Default stack is ~8MB, we use 64MB to support recursive algorithms
            let builder = std::thread::Builder::new().stack_size(64 * 1024 * 1024);
            let code_clone = code.clone();
            let handle = match builder.spawn(move || {
                if let Err(e) = interpret_code(&code_clone) {
                    eprintln!("Error: {}", e);
                }
            }) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("Failed to spawn interpreter thread: {}", e);
                    std::process::exit(1);
                }
            };

            if let Err(payload) = handle.join() {
                // Surface the actual panic message, not a hardcoded string.
                let msg = payload
                    .downcast_ref::<&'static str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                    .unwrap_or("interpreter thread panicked (non-string payload)");
                eprintln!("Interpreter panic: {}", msg);
                std::process::exit(1);
            }
        }
    }
}
