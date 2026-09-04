//! The bridge between the Lift compiler front-end and the language server.
//!
//! `analyze` runs the exact pipeline the CLI uses — `grammar::ProgramParser`
//! then `Expr::prepare` (symbol resolution + type checking) — and turns every
//! error into an LSP diagnostic. Alongside the diagnostics it produces a
//! [`Snapshot`]: the completion items and the definition/reference [`Index`]
//! for the revision that was analyzed.
//!
//! [`analyze_isolated`] is what the server calls: the same analysis on its own
//! thread with a 64 MB stack, with panics turned into a diagnostic, so a
//! pathological document (a 600-term `1 + 1 + …` overflows the 8 MB default
//! stack) can neither crash the process nor stall the serve task.

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

use ropey::Rope;
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, Range};

use crate::lsp::completion::{self, CompletionSnapshot};
use crate::lsp::conversions::span_to_range;
use crate::lsp::index::Index;
use crate::semantic::CompileError;
use crate::symboltable::SymbolTable;

/// Stack for the analysis thread. Matches the stack the CLI runs programs on
/// (`src/main.rs`), so anything the CLI can check, the server can too.
pub const ANALYSIS_STACK_SIZE: usize = 64 * 1024 * 1024;

/// Everything the server keeps about a revision that parsed: what to offer
/// for completion, and where every name is defined and used.
///
/// Both members are plain owned data. The `SymbolTable` itself holds `Rc<str>`
/// and so is neither `Send` nor `Sync`; the server needs to hold this across
/// `.await` points.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub completions: CompletionSnapshot,
    pub index: Index,
}

impl Snapshot {
    /// The snapshot for a document that has never parsed: keywords and
    /// built-in methods, no definitions.
    pub fn builtins_only() -> Snapshot {
        let index = Index::default();
        Snapshot {
            completions: completion::snapshot(&builtins_only(), &index),
            index,
        }
    }
}

/// Diagnostics for a document, plus the snapshot its symbols imply.
///
/// `snapshot` is `Some` whenever the text parsed — even if semantic analysis
/// then failed, since a partially-prepared symbol table still holds every
/// symbol resolved before the error, which is exactly what completion wants.
/// It is `None` only when parsing failed outright, in which case there is no
/// AST to walk and the caller should keep its last good snapshot.
#[derive(Debug)]
pub struct Analysis {
    pub diagnostics: Vec<Diagnostic>,
    pub snapshot: Option<Snapshot>,
}

impl Analysis {
    /// The result reported when the analyzer itself failed (panicked, or its
    /// thread could not be started): one diagnostic at the top of the
    /// document, no snapshot.
    pub fn internal_error(message: String) -> Analysis {
        Analysis {
            diagnostics: vec![Diagnostic {
                range: Range::default(),
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some("lift".to_string()),
                message: format!("internal error: {message}"),
                ..Default::default()
            }],
            snapshot: None,
        }
    }
}

/// Analyze a document: parse, then run the same `prepare` pass the CLI uses.
/// Every error `prepare` reports becomes a diagnostic, in the order reported;
/// a parse error yields a single diagnostic at the offending token.
pub fn analyze(rope: &Rope) -> Analysis {
    let text = rope.to_string();
    let parser = crate::grammar::ProgramParser::new();
    match parser.parse(&text) {
        Err(e) => Analysis {
            diagnostics: vec![compile_error_to_diagnostic(
                &CompileError::from_parse_error(&e),
                rope,
            )],
            snapshot: None,
        },
        Ok(mut ast) => {
            let mut symbols = SymbolTable::new();
            let diagnostics = match ast.prepare(&mut symbols) {
                Ok(()) => Vec::new(),
                Err(errors) => errors
                    .iter()
                    .map(|ce| compile_error_to_diagnostic(ce, rope))
                    .collect(),
            };
            let index = Index::build(&ast, &text);
            Analysis {
                diagnostics,
                snapshot: Some(Snapshot {
                    completions: completion::snapshot(&symbols, &index),
                    index,
                }),
            }
        }
    }
}

/// [`analyze`] on a dedicated thread with [`ANALYSIS_STACK_SIZE`] of stack,
/// with a panic in the front end reported as a diagnostic instead of taking
/// the process down. Blocks the calling thread until the analysis finishes.
pub fn analyze_isolated(rope: &Rope) -> Analysis {
    let rope = rope.clone();
    run_on_big_stack(move || analyze(&rope)).unwrap_or_else(Analysis::internal_error)
}

/// Run `f` to completion on a fresh thread with a large stack, returning its
/// result or a description of the panic that stopped it.
fn run_on_big_stack<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let handle = std::thread::Builder::new()
        .name("lift-analysis".to_string())
        .stack_size(ANALYSIS_STACK_SIZE)
        .spawn(move || catch_unwind(AssertUnwindSafe(f)))
        .map_err(|e| format!("could not start the analysis thread: {e}"))?;
    match handle.join() {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(payload)) | Err(payload) => Err(format!(
            "the analyzer panicked: {}",
            panic_message(payload.as_ref())
        )),
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Just the diagnostics from [`analyze`], for callers that don't need symbols.
pub fn diagnostics(rope: &Rope) -> Vec<Diagnostic> {
    analyze(rope).diagnostics
}

/// A symbol table seeded with built-ins only — the fallback for a document that
/// has never parsed, so completion still offers keywords and built-in methods.
pub fn builtins_only() -> SymbolTable {
    let mut symbols = SymbolTable::new();
    let _ = symbols.add_builtins();
    symbols
}

/// Best-effort snapshot for a standalone snippet: parse + prepare, ignoring
/// any errors, falling back to [`Snapshot::builtins_only`] when the text
/// doesn't parse. The server keeps the last snapshot that parsed instead;
/// this is for tests and one-off callers.
pub fn snapshot_for(text: &str) -> Snapshot {
    analyze(&Rope::from_str(text))
        .snapshot
        .unwrap_or_else(Snapshot::builtins_only)
}

fn compile_error_to_diagnostic(e: &CompileError, rope: &Rope) -> Diagnostic {
    Diagnostic {
        range: span_to_range(rope, e.span()),
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some("lift".to_string()),
        message: format!("{}: {}", e.kind().name(), e.message()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diags(src: &str) -> Vec<Diagnostic> {
        diagnostics(&Rope::from_str(src))
    }

    /// The substring of `src` covered by a diagnostic's range, for asserting
    /// the squiggle lands on the right text.
    fn covered<'a>(src: &'a str, d: &Diagnostic) -> &'a str {
        let rope = Rope::from_str(src);
        let start = crate::lsp::conversions::position_to_byte(&rope, d.range.start);
        let end = crate::lsp::conversions::position_to_byte(&rope, d.range.end);
        &src[start..end]
    }

    #[test]
    fn clean_program_has_no_diagnostics() {
        assert!(diags("let x = 5;\noutput(x)").is_empty());
    }

    #[test]
    fn parse_error_is_reported() {
        let d = diags("let x = ;");
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].severity, Some(DiagnosticSeverity::ERROR));
        assert!(
            d[0].message.starts_with("Parse Error: "),
            "got: {}",
            d[0].message
        );
    }

    #[test]
    fn parse_error_lands_on_the_unexpected_token() {
        let src = "let x = ;";
        let d = diags(src);
        assert_eq!(covered(src, &d[0]), ";");
        assert!(
            d[0].message.contains("unexpected token"),
            "got: {}",
            d[0].message
        );
    }

    #[test]
    fn unexpected_end_of_input_is_reported_at_the_end() {
        let src = "let x = 1 +";
        let d = diags(src);
        assert_eq!(d.len(), 1);
        assert!(
            d[0].message.contains("end of input"),
            "got: {}",
            d[0].message
        );
        assert_eq!(d[0].range.start.line, 0);
        assert_eq!(d[0].range.start.character, src.len() as u32);
    }

    #[test]
    fn undefined_variable_points_at_the_name() {
        let src = "let x = 5;\nlet y = bogus + 1;\noutput(x)";
        let d = diags(src);
        let undef = d
            .iter()
            .find(|d| d.message.contains("bogus"))
            .expect("expected an undefined-variable diagnostic");
        assert_eq!(covered(src, undef), "bogus");
    }

    #[test]
    fn annotation_mismatch_points_at_the_value() {
        let src = "let z: Int = true;\noutput(z)";
        let d = diags(src);
        let mismatch = d
            .iter()
            .find(|d| d.message.contains("mismatch"))
            .expect("expected a type-mismatch diagnostic");
        assert_eq!(covered(src, mismatch), "true");
    }

    #[test]
    fn immutable_assignment_is_reported_with_span() {
        let src = "let x = 1;\nx := 2";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("immutable"))
            .expect("expected an immutable-assignment diagnostic");
        assert_eq!(covered(src, err), "x := 2");
    }

    /// Operators carry their own span, so a bad operation is squiggled exactly.
    #[test]
    fn binary_op_mismatch_points_at_the_operation() {
        let src = "let ok = 1;\nlet bad: Int = 1 + 'a';\noutput(ok)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("mismatch"))
            .expect("expected a type-mismatch diagnostic");
        assert_eq!(covered(src, err), "1 + 'a'");
    }

    #[test]
    fn error_inside_function_body_points_at_the_expression() {
        let src = "let x = 1;\nfunction f(): Int { 1 + 'a' };\noutput(x)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("mismatch"))
            .expect("expected a type-mismatch diagnostic");
        assert_eq!(covered(src, err), "1 + 'a'");
    }

    #[test]
    fn call_argument_mismatch_points_at_the_argument() {
        let src = "function f(n: Int): Int { n };\nlet y = f(n: 'a');\noutput(y)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("mismatch"))
            .expect("expected a type-mismatch diagnostic");
        assert_eq!(covered(src, err), "'a'");
    }

    #[test]
    fn if_condition_error_points_at_the_condition() {
        let src = "let x = if 1 { 2 } else { 3 };\noutput(x)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("condition"))
            .expect("expected an if-condition diagnostic");
        assert_eq!(covered(src, err), "1");
    }

    #[test]
    fn list_element_mismatch_points_at_the_element() {
        let src = "let l = [1, 2, 'three'];\noutput(l)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("compatible"))
            .expect("expected a list-element diagnostic");
        assert_eq!(covered(src, err), "'three'");
    }

    #[test]
    fn return_type_mismatch_points_at_the_tail_expression() {
        let src = "function f(): Int {\n    let a = 1;\n    'nope'\n};\noutput(f())";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("return type"))
            .expect("expected a return-type diagnostic");
        assert_eq!(covered(src, err), "'nope'");
    }

    /// Symbol-table errors have no node of their own; they are placed at the
    /// statement that triggered them.
    #[test]
    fn duplicate_definition_points_at_the_second_let() {
        let src = "let x = 1;\nlet x = 2;\noutput(x)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("already defined"))
            .expect("expected a duplicate-definition diagnostic");
        assert_eq!(covered(src, err), "let x = 2");
    }

    #[test]
    fn unknown_type_points_at_the_let() {
        let src = "let x: Nope = 1;\noutput(x)";
        let d = diags(src);
        let err = d
            .iter()
            .find(|d| d.message.contains("Unknown type"))
            .expect("expected an unknown-type diagnostic");
        assert_eq!(covered(src, err), "let x: Nope = 1");
    }

    /// A float map key used to panic inside the parser (and would have taken
    /// the server down); it is a parse error now, located on the key.
    #[test]
    fn float_map_key_is_a_parse_error_on_the_key() {
        let src = "let m = #{1.5: 'a'};\noutput(m)";
        let d = diags(src);
        assert_eq!(d.len(), 1);
        assert!(d[0].message.contains("not Flt"), "got: {}", d[0].message);
        assert_eq!(covered(src, &d[0]), "1.5");
    }

    /// Literal overflow used to `unwrap` inside the parser.
    #[test]
    fn integer_literal_overflow_is_a_parse_error_on_the_literal() {
        let src = "let x = 99999999999999999999;\noutput(x)";
        let d = diags(src);
        assert_eq!(d.len(), 1);
        assert!(
            d[0].message.contains("out of range"),
            "got: {}",
            d[0].message
        );
        assert_eq!(covered(src, &d[0]), "99999999999999999999");
    }

    #[test]
    fn every_reported_error_is_published_in_order() {
        // Whatever number of errors `prepare` reports, they all come through,
        // in the order reported, each with its own location.
        let src = "let a: Int = 'x';\nlet b: Str = 1;\noutput(a)";
        let mut ast = crate::grammar::ProgramParser::new().parse(src).unwrap();
        let mut symbols = SymbolTable::new();
        let expected: Vec<String> = match ast.prepare(&mut symbols) {
            Ok(()) => Vec::new(),
            Err(errors) => errors
                .iter()
                .map(|e| format!("{}: {}", e.kind().name(), e.message()))
                .collect(),
        };
        assert!(!expected.is_empty());
        let got: Vec<String> = diags(src).into_iter().map(|d| d.message).collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn snapshot_is_kept_when_only_type_checking_fails() {
        let a = analyze(&Rope::from_str(
            "let s = 'hi';\nlet z: Int = true;\noutput(s)",
        ));
        assert!(!a.diagnostics.is_empty());
        let snapshot = a.snapshot.expect("a parsed document has a snapshot");
        assert!(snapshot.index.definitions().iter().any(|d| d.name == "s"));
    }

    #[test]
    fn no_snapshot_when_parsing_fails() {
        let a = analyze(&Rope::from_str("let = ;"));
        assert!(a.snapshot.is_none());
    }

    /// A 2000-term expression needs far more than the 8 MB the server's own
    /// task has; the isolated analysis runs it on a 64 MB stack.
    #[test]
    fn deeply_nested_expression_does_not_crash() {
        let terms = vec!["1"; 2000].join(" + ");
        let src = format!("let x = {terms};\noutput(x)");
        let a = analyze_isolated(&Rope::from_str(&src));
        assert!(
            a.diagnostics
                .iter()
                .all(|d| !d.message.starts_with("internal error")),
            "got: {:?}",
            a.diagnostics
        );
        assert!(a.snapshot.is_some());
    }

    #[test]
    fn a_panic_becomes_a_diagnostic_instead_of_propagating() {
        let err = run_on_big_stack(|| -> () { panic!("boom") }).unwrap_err();
        assert!(err.contains("boom"), "got: {err}");
        let a = Analysis::internal_error(err);
        assert_eq!(a.diagnostics.len(), 1);
        assert!(a.diagnostics[0].message.contains("internal error"));
        assert!(a.diagnostics[0].message.contains("boom"));
        assert!(a.snapshot.is_none());
    }

    #[test]
    fn isolated_analysis_matches_in_thread_analysis() {
        let rope = Rope::from_str("let z: Int = true;\noutput(z)");
        let direct: Vec<String> = analyze(&rope)
            .diagnostics
            .into_iter()
            .map(|d| d.message)
            .collect();
        let isolated: Vec<String> = analyze_isolated(&rope)
            .diagnostics
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert_eq!(direct, isolated);
    }
}
