// Semantic Analysis Module
// This module handles type checking, symbol table population, and semantic validation

use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Span};

// Export submodules
pub mod symbol_processing;
pub mod type_inference;
pub mod typecheck;
pub mod typecheck_collections;
pub mod typecheck_control;
pub mod typecheck_expr;
pub mod typecheck_functions;
pub mod typecheck_structs;

// Re-export main public functions
pub use symbol_processing::add_symbols;
pub use type_inference::determine_type_with_symbols;
pub use typecheck::typecheck;

// Debug flag for semantic analysis
pub const DEBUG: bool = false;

// ============================================================================
// Error Types
// ============================================================================

#[derive(Clone, Debug)]
pub enum CompileErrorType {
    /// The source could not be parsed.
    Parse,
    Structure,
    Name,
    TypeCheck,
}

impl CompileErrorType {
    pub fn name(&self) -> String {
        match self {
            CompileErrorType::Parse => "Parse Error",
            CompileErrorType::TypeCheck => "Type check Error",
            CompileErrorType::Name => "Name Error",
            CompileErrorType::Structure => "Structure Error",
        }
        .to_string()
    }
}

#[derive(Debug, Clone)]
pub struct CompileError {
    error_type: CompileErrorType,
    /// Source byte range `[start, end)` of the offending construct. A zero
    /// span (`Span::NONE`) means the location is unknown / synthesized.
    span: Span,
    msg: String,
}

impl CompileError {
    pub fn structure(msg: &str, span: impl Into<Span>) -> Self {
        Self {
            error_type: CompileErrorType::Structure,
            span: span.into(),
            msg: msg.to_string(),
        }
    }

    pub fn name(msg: &str, span: impl Into<Span>) -> Self {
        Self {
            error_type: CompileErrorType::Name,
            span: span.into(),
            msg: msg.to_string(),
        }
    }

    pub fn typecheck(msg: &str, span: impl Into<Span>) -> Self {
        Self {
            error_type: CompileErrorType::TypeCheck,
            span: span.into(),
            msg: msg.to_string(),
        }
    }

    /// Convert a LALRPOP parse error into a positioned compile error, so the
    /// CLI, REPL and language server report syntax errors exactly like every
    /// other error. Errors raised from grammar actions (`User`) carry their
    /// own span; the other variants carry byte offsets.
    pub fn from_parse_error<T: std::fmt::Display>(
        e: &lalrpop_util::ParseError<usize, T, crate::syntax::ParseUserError>,
    ) -> Self {
        use lalrpop_util::ParseError;
        let (span, msg) = match e {
            ParseError::InvalidToken { location } => {
                (Span(*location, *location), "invalid token".to_string())
            }
            ParseError::UnrecognizedEof { location, expected } => (
                Span(*location, *location),
                format!("unexpected end of input{}", expected_list(expected)),
            ),
            ParseError::UnrecognizedToken {
                token: (start, tok, end),
                expected,
            } => (
                Span(*start, *end),
                format!("unexpected token `{tok}`{}", expected_list(expected)),
            ),
            ParseError::ExtraToken {
                token: (start, tok, end),
            } => (Span(*start, *end), format!("extra token `{tok}`")),
            ParseError::User { error } => (error.span, error.message.to_string()),
        };
        Self {
            error_type: CompileErrorType::Parse,
            span,
            msg,
        }
    }

    /// Source byte range of the error, for mapping to editor positions.
    pub fn span(&self) -> Span {
        self.span
    }

    /// Use `fallback` as this error's location if it has none of its own.
    ///
    /// Every AST node carries a span and reports its errors with it. The
    /// symbol table and the type resolver have no node to speak of, so their
    /// errors (duplicate definitions, unknown type names) are raised without
    /// a location; the enclosing statement supplies one as the error
    /// propagates out.
    pub fn or_span(mut self, fallback: Span) -> Self {
        if self.span.is_none() {
            self.span = fallback;
        }
        self
    }

    pub fn message(&self) -> &str {
        &self.msg
    }

    pub fn kind(&self) -> &CompileErrorType {
        &self.error_type
    }

    /// Render for humans, resolving the span to a 1-based line and column
    /// against the source the error came from.
    ///
    /// Prefer this over `Display` anywhere the source text is at hand — the
    /// `Display` impl has only byte offsets to work with. The language server
    /// uses [`CompileError::span`] directly to build LSP ranges instead.
    pub fn display_with_source(&self, src: &str) -> String {
        let (line, col) = offset_to_line_col(src, self.span.start());
        format!(
            "{}: line {line}, col {col}: {}",
            self.error_type.name(),
            self.msg
        )
    }
}

/// The "; expected one of: …" suffix for a parse error, or nothing when the
/// parser has no suggestions.
fn expected_list(expected: &[String]) -> String {
    if expected.is_empty() {
        String::new()
    } else {
        format!("; expected one of: {}", expected.join(", "))
    }
}

/// Convert a byte offset into a 1-based (line, column) pair. Columns count
/// Unicode scalar values, not bytes.
pub fn offset_to_line_col(src: &str, offset: usize) -> (usize, usize) {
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

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Raw byte offsets: without the source text there is no line/column to
        // report. Callers holding the source should use `display_with_source`.
        write!(
            f,
            "{}: bytes {}..{}: {}",
            &self.error_type.name(),
            self.span.start(),
            self.span.end(),
            self.msg
        )
    }
}

impl std::error::Error for CompileError {}

// ============================================================================
// Type Resolution Helpers
// ============================================================================

/// Helper: Resolve TypeRef to underlying type (internal use only)
pub(crate) fn resolve_type_alias(data_type: &DataType, symbols: &SymbolTable) -> DataType {
    let mut resolved = data_type.clone();
    let mut visited = std::collections::HashSet::new();

    while let DataType::TypeRef(name) = &resolved {
        // Prevent infinite loops
        if !visited.insert(name.clone()) {
            break;
        }

        // Look up the type using lookup_type
        if let Some(underlying_type) = symbols.lookup_type(name, 0) {
            resolved = underlying_type;
        } else {
            // Type not found, leave as TypeRef
            break;
        }
    }

    resolved
}

/// Resolve TypeRef to actual types (public API)
pub fn resolve_type(
    data_type: &DataType,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    match data_type {
        DataType::TypeRef(name) => match symbols.lookup_type(name, scope) {
            Some(resolved_type) => Ok(resolved_type),
            None => Err(CompileError::name(
                &format!("Unknown type: {}", name),
                (0, 0),
            )),
        },
        DataType::List { element_type } => {
            let resolved_element = resolve_type(element_type, symbols, scope)?;
            Ok(DataType::List {
                element_type: Box::new(resolved_element),
            })
        }
        DataType::Map {
            key_type,
            value_type,
        } => {
            let resolved_key = resolve_type(key_type, symbols, scope)?;
            let resolved_value = resolve_type(value_type, symbols, scope)?;
            Ok(DataType::Map {
                key_type: Box::new(resolved_key),
                value_type: Box::new(resolved_value),
            })
        }
        // Built-in types and others pass through unchanged
        _ => Ok(data_type.clone()),
    }
}

// ============================================================================
// Type Compatibility Helpers
// ============================================================================

/// Helper function to check if two types are compatible
pub(crate) fn types_compatible(t1: &DataType, t2: &DataType) -> bool {
    match (t1, t2) {
        (DataType::Unsolved, _) | (_, DataType::Unsolved) => true,
        (DataType::Int, DataType::Int) => true,
        (DataType::Flt, DataType::Flt) => true,
        (DataType::Str, DataType::Str) => true,
        (DataType::Bool, DataType::Bool) => true,
        (DataType::Int, DataType::Flt) | (DataType::Flt, DataType::Int) => true, // Numeric compatibility
        (DataType::List { element_type: e1 }, DataType::List { element_type: e2 }) => {
            types_compatible(e1, e2)
        }
        (
            DataType::Map {
                key_type: k1,
                value_type: v1,
            },
            DataType::Map {
                key_type: k2,
                value_type: v2,
            },
        ) => types_compatible(k1, k2) && types_compatible(v1, v2),
        (DataType::Range, DataType::Range) => {
            // For now, all ranges are compatible with each other
            // In the future we might want to check the bounds
            true
        }
        // Struct compatibility - check field names and types match
        (DataType::Struct(d1), DataType::Struct(d2)) => {
            if d1.fields.len() != d2.fields.len() {
                return false;
            }
            // Check that all field names and types match (order matters)
            d1.fields.iter().zip(d2.fields.iter()).all(|(p1, p2)| {
                p1.name == p2.name && types_compatible(&p1.data_type, &p2.data_type)
            })
        }
        // TypeRef compatibility - same name means compatible
        (DataType::TypeRef(name1), DataType::TypeRef(name2)) => name1 == name2,
        // TypeRef ↔ Struct compatibility - a TypeRef matching a Struct's name
        (DataType::TypeRef(name), DataType::Struct(def))
        | (DataType::Struct(def), DataType::TypeRef(name)) => *name == def.name,
        // Unit only matches Unit.
        (DataType::Unit, DataType::Unit) => true,
        // Function-type compatibility: same arity, compatible param/return types.
        (
            DataType::Fn {
                params: p1,
                return_type: r1,
            },
            DataType::Fn {
                params: p2,
                return_type: r2,
            },
        ) => {
            p1.len() == p2.len()
                && p1
                    .iter()
                    .zip(p2.iter())
                    .all(|(a, b)| types_compatible(a, b))
                && types_compatible(r1, r2)
        }
        _ => false,
    }
}

/// Like [`types_compatible`], but resolves `TypeRef` aliases — including ones
/// nested inside list and map types — before comparing.
///
/// Use this when either side may be a user-defined type alias; use the plain
/// `types_compatible` when both sides are already resolved.
pub(crate) fn types_compatible_with_resolution(
    t1: &DataType,
    t2: &DataType,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<bool, CompileError> {
    // Resolve TypeRefs first
    let resolved_t1 = if matches!(t1, DataType::TypeRef(_)) {
        resolve_type(t1, symbols, scope)?
    } else {
        t1.clone()
    };

    let resolved_t2 = if matches!(t2, DataType::TypeRef(_)) {
        resolve_type(t2, symbols, scope)?
    } else {
        t2.clone()
    };

    // For complex types, recursively resolve nested TypeRefs
    match (&resolved_t1, &resolved_t2) {
        (DataType::List { element_type: e1 }, DataType::List { element_type: e2 }) => {
            types_compatible_with_resolution(e1, e2, symbols, scope)
        }
        (
            DataType::Map {
                key_type: k1,
                value_type: v1,
            },
            DataType::Map {
                key_type: k2,
                value_type: v2,
            },
        ) => {
            let keys_match = types_compatible_with_resolution(k1, k2, symbols, scope)?;
            let values_match = types_compatible_with_resolution(v1, v2, symbols, scope)?;
            Ok(keys_match && values_match)
        }
        _ => Ok(types_compatible(&resolved_t1, &resolved_t2)),
    }
}
