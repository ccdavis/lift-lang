//! The bridge between the Lift compiler front-end and the language server.
//!
//! `analyze` runs the exact pipeline the CLI uses — `grammar::ProgramParser`
//! then `Expr::prepare` (symbol resolution + type checking) — and turns parse
//! errors and `CompileError`s into LSP diagnostics. `analyze_symbols` re-runs
//! the front-end purely to recover the symbol table for completion.

use lalrpop_util::ParseError;
use ropey::Rope;
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, Range};

use crate::lsp::conversions::{byte_to_position, span_to_range};
use crate::semantic::CompileError;
use crate::symboltable::SymbolTable;

/// Produce diagnostics for a document. A parse failure yields a single
/// diagnostic at the offending token; otherwise semantic errors from
/// `prepare` are mapped through their source spans.
pub fn analyze(rope: &Rope) -> Vec<Diagnostic> {
    let text = rope.to_string();
    let parser = crate::grammar::ProgramParser::new();
    match parser.parse(&text) {
        Err(e) => vec![parse_error_to_diagnostic(&e, rope)],
        Ok(mut ast) => {
            let mut symbols = SymbolTable::new();
            match ast.prepare(&mut symbols) {
                Ok(()) => Vec::new(),
                Err(errors) => errors
                    .iter()
                    .map(|ce| compile_error_to_diagnostic(ce, rope))
                    .collect(),
            }
        }
    }
}

/// Best-effort symbol table for completion: parse + prepare, ignoring any
/// errors (a partially-prepared table still holds the symbols defined so far).
/// If parsing fails entirely, we still return a table seeded with built-ins.
pub fn analyze_symbols(text: &str) -> SymbolTable {
    let mut symbols = SymbolTable::new();
    let parser = crate::grammar::ProgramParser::new();
    match parser.parse(text) {
        Ok(mut ast) => {
            let _ = ast.prepare(&mut symbols);
        }
        Err(_) => {
            let _ = symbols.add_builtins();
        }
    }
    symbols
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

/// Generic over the parser's token/error types so it works with whatever the
/// LALRPOP built-in lexer produces. All variants carry byte offsets.
fn parse_error_to_diagnostic<T: std::fmt::Display, E: std::fmt::Display>(
    e: &ParseError<usize, T, E>,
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
        ParseError::User { error } => (0, 0, format!("{error}")),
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
        analyze(&Rope::from_str(src))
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
    fn type_mismatch_points_at_the_let() {
        let src = "let z: Int = true;\noutput(z)";
        let d = diags(src);
        let mismatch = d
            .iter()
            .find(|d| d.message.contains("mismatch"))
            .expect("expected a type-mismatch diagnostic");
        // Span covers the whole `let` statement.
        assert_eq!(covered(src, mismatch), "let z: Int = true");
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
}
