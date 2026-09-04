//! The bridge between the Lift compiler front-end and the language server.
//!
//! `analyze` runs the exact pipeline the CLI uses — `grammar::ProgramParser`
//! then `Expr::prepare` (symbol resolution + type checking) — and turns parse
//! errors and `CompileError`s into LSP diagnostics. `analyze_symbols` re-runs
//! the front-end purely to recover the symbol table for completion.

use lalrpop_util::ParseError;
use ropey::Rope;
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, Range};

use crate::lsp::completion::{self, CompletionSnapshot};
use crate::lsp::conversions::{byte_to_position, span_to_range};
use crate::semantic::CompileError;
use crate::symboltable::SymbolTable;
use crate::syntax::ParseUserError;

/// Diagnostics for a document, plus the completion items its symbols imply.
///
/// `completions` is `Some` whenever the text parsed — even if semantic analysis
/// then failed, since a partially-prepared symbol table still holds every symbol
/// resolved before the error, which is exactly what completion wants. It is
/// `None` only when parsing failed outright, in which case there is no AST to
/// walk and the caller should keep its last good snapshot.
///
/// Note this carries a [`CompletionSnapshot`] rather than the `SymbolTable`
/// itself: the table holds `Rc<str>` and so is neither `Send` nor `Sync`, and
/// the server needs to hold this across `.await` points.
pub struct Analysis {
    pub diagnostics: Vec<Diagnostic>,
    pub completions: Option<CompletionSnapshot>,
}

/// Analyze a document: parse, then run the same `prepare` pass the CLI uses.
/// A parse failure yields a single diagnostic at the offending token;
/// otherwise semantic errors are mapped through their source spans.
pub fn analyze(rope: &Rope) -> Analysis {
    let text = rope.to_string();
    let parser = crate::grammar::ProgramParser::new();
    match parser.parse(&text) {
        Err(e) => Analysis {
            diagnostics: vec![parse_error_to_diagnostic(&e, rope)],
            completions: None,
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
            Analysis {
                diagnostics,
                completions: Some(completion::snapshot(&symbols)),
            }
        }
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

/// Best-effort symbol table for a standalone snippet: parse + prepare, ignoring
/// any errors. Falls back to [`builtins_only`] when the text doesn't parse.
///
/// Callers that can do better — the server keeps the last snapshot that parsed —
/// should prefer that.
pub fn analyze_symbols(text: &str) -> SymbolTable {
    let mut symbols = SymbolTable::new();
    let parser = crate::grammar::ProgramParser::new();
    match parser.parse(text) {
        Ok(mut ast) => {
            let _ = ast.prepare(&mut symbols);
            symbols
        }
        Err(_) => builtins_only(),
    }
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

/// Generic over the parser's token type so it works with whatever the LALRPOP
/// built-in lexer produces. Every variant carries byte offsets; errors raised
/// from grammar actions (`User`) carry their own span.
fn parse_error_to_diagnostic<T: std::fmt::Display>(
    e: &ParseError<usize, T, ParseUserError>,
    rope: &Rope,
) -> Diagnostic {
    let (start, end, message) = match e {
        ParseError::InvalidToken { location } => {
            (*location, *location, "invalid token".to_string())
        }
        ParseError::UnrecognizedEof { location, expected } => (
            *location,
            *location,
            format!("unexpected end of input{}", expected_suffix(expected)),
        ),
        ParseError::UnrecognizedToken {
            token: (s, tok, e),
            expected,
        } => (
            *s,
            *e,
            format!("unexpected token `{tok}`{}", expected_suffix(expected)),
        ),
        ParseError::ExtraToken { token: (s, tok, e) } => (*s, *e, format!("extra token `{tok}`")),
        ParseError::User { error } => (
            error.span.start(),
            error.span.end(),
            error.message.to_string(),
        ),
    };
    Diagnostic {
        range: Range::new(byte_to_position(rope, start), byte_to_position(rope, end)),
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some("lift".to_string()),
        message,
        ..Default::default()
    }
}

fn expected_suffix(expected: &[String]) -> String {
    if expected.is_empty() {
        String::new()
    } else {
        format!("; expected one of: {}", expected.join(", "))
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
        assert!(d[0].message.contains("out of range"), "got: {}", d[0].message);
        assert_eq!(covered(src, &d[0]), "99999999999999999999");
    }
}
