//! Semantic analysis: name resolution and type checking.
//!
//! [`analyze`] is the entry point. It walks the program once: every node is
//! resolved (variables and functions bound to their symbol-table indices,
//! scopes created, declarations registered) and typed in the same visit, so
//! there is exactly one place a type is inferred — the [`typecheck::Checker`].
//! The checked type of every variable and function is written back into the
//! symbol table, and into the `Let`, `ListLiteral` and `MapLiteral` nodes, for
//! the backends to read.
//!
//! The rules the analyser enforces are recorded in `docs/SEMANTICS.md`.

use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Operator, Span};

pub mod set_checking;
pub(crate) mod symbol_processing;
pub(crate) mod type_inference;
pub(crate) mod typecheck;
pub(crate) mod typecheck_collections;
pub(crate) mod typecheck_control;
pub(crate) mod typecheck_enums;
pub(crate) mod typecheck_expr;
pub(crate) mod typecheck_functions;
pub(crate) mod typecheck_structs;

// The public surface: the analysis pass (used by `Expr::prepare`), the
// read-only type query the backends use, and the error type.
pub use type_inference::determine_type_with_symbols;
pub use typecheck::analyze;

// ============================================================================
// Error Types
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
pub enum CompileErrorType {
    /// The source could not be parsed.
    Parse,
    Structure,
    Name,
    TypeCheck,
    /// The JIT backend could not compile a program that passed analysis
    /// (an internal inconsistency or an unsupported construct).
    Codegen,
}

impl CompileErrorType {
    pub fn name(&self) -> String {
        match self {
            CompileErrorType::Parse => "Parse Error",
            CompileErrorType::TypeCheck => "Type check Error",
            CompileErrorType::Name => "Name Error",
            CompileErrorType::Structure => "Structure Error",
            CompileErrorType::Codegen => "Compilation Error",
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
    /// A consequence of an error that has already been reported: a use of a
    /// variable or type whose definition failed. Silent errors stop checking
    /// of the statement they occur in but are never shown to the user.
    silent: bool,
}

impl CompileError {
    fn new(error_type: CompileErrorType, msg: &str, span: impl Into<Span>) -> Self {
        Self {
            error_type,
            span: span.into(),
            msg: msg.to_string(),
            silent: false,
        }
    }

    pub fn structure(msg: &str, span: impl Into<Span>) -> Self {
        Self::new(CompileErrorType::Structure, msg, span)
    }

    pub fn name(msg: &str, span: impl Into<Span>) -> Self {
        Self::new(CompileErrorType::Name, msg, span)
    }

    pub fn typecheck(msg: &str, span: impl Into<Span>) -> Self {
        Self::new(CompileErrorType::TypeCheck, msg, span)
    }

    /// A failure in the JIT backend, located at the expression being
    /// compiled when it happened.
    pub fn codegen(msg: &str, span: impl Into<Span>) -> Self {
        Self::new(CompileErrorType::Codegen, msg, span)
    }

    /// An inconsistency in the analyser itself (for example a type left
    /// unresolved after a successful check). Reported like a type error so it
    /// cannot reach a backend.
    pub(crate) fn internal(msg: &str, span: impl Into<Span>) -> Self {
        Self::new(
            CompileErrorType::TypeCheck,
            &format!("internal error: {msg}"),
            span,
        )
    }

    /// See the `silent` field: an error caused by one already reported.
    pub(crate) fn silent() -> Self {
        Self {
            error_type: CompileErrorType::TypeCheck,
            span: Span::NONE,
            msg: String::new(),
            silent: true,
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
            silent: false,
        }
    }

    pub(crate) fn is_silent(&self) -> bool {
        self.silent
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
// Type resolution
// ============================================================================

/// Resolve every alias in `data_type`, as seen from `scope`, to the type it
/// stands for. Aliases chain to any depth; a cycle is an error.
///
/// A reference to a struct or enum resolves to its definition (both are
/// nominal, so that is as far as resolution goes). List, map and function
/// types are resolved component-wise. Errors carry no span; the caller
/// supplies the node's.
pub(crate) fn resolve_type(
    data_type: &DataType,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let mut trail = Vec::new();
    resolve_with_trail(data_type, symbols, scope, &mut trail)
}

fn resolve_with_trail(
    data_type: &DataType,
    symbols: &SymbolTable,
    scope: usize,
    trail: &mut Vec<String>,
) -> Result<DataType, CompileError> {
    match data_type {
        DataType::IntConstraint(e) => Ok(DataType::IntSubset(set_checking::domain(
            e, symbols, scope, trail,
        )?)),
        DataType::Set { element_type } => Ok(DataType::Set {
            element_type: Box::new(resolve_with_trail(element_type, symbols, scope, trail)?),
        }),
        DataType::TypeRef(name) => {
            if let Some(first) = trail.iter().position(|n| n == name) {
                let mut chain: Vec<&str> = trail[first..].iter().map(String::as_str).collect();
                chain.push(name);
                return Err(CompileError::typecheck(
                    &format!("type alias cycle: {}", chain.join(" -> ")),
                    Span::NONE,
                ));
            }
            let Some((defining_scope, target)) = symbols.lookup_type_with_scope(name, scope) else {
                return Err(CompileError::name(
                    &format!("Unknown type: {name}"),
                    Span::NONE,
                ));
            };
            if matches!(target, DataType::Struct(_) | DataType::Enum(_)) {
                return Ok(target);
            }
            // The alias's own definition is read in the scope that defined it,
            // not the scope of the use.
            trail.push(name.clone());
            let resolved = resolve_with_trail(&target, symbols, defining_scope, trail);
            trail.pop();
            resolved
        }
        DataType::List { element_type } => Ok(DataType::List {
            element_type: Box::new(resolve_with_trail(element_type, symbols, scope, trail)?),
        }),
        DataType::Map {
            key_type,
            value_type,
        } => Ok(DataType::Map {
            key_type: Box::new(resolve_with_trail(key_type, symbols, scope, trail)?),
            value_type: Box::new(resolve_with_trail(value_type, symbols, scope, trail)?),
        }),
        DataType::Fn {
            params,
            return_type,
        } => {
            let mut labels = std::collections::HashSet::new();
            for param in params {
                if !labels.insert(param.name.as_str()) {
                    return Err(CompileError::structure(
                        &format!(
                            "function type label '{}' appears more than once",
                            param.name
                        ),
                        param.span,
                    ));
                }
            }
            Ok(DataType::Fn {
                params: params
                    .iter()
                    .map(|p| {
                        Ok(crate::syntax::FnTypeParam {
                            name: p.name.clone(),
                            data_type: resolve_with_trail(&p.data_type, symbols, scope, trail)?,
                            span: p.span,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                return_type: Box::new(resolve_with_trail(return_type, symbols, scope, trail)?),
            })
        }
        _ => Ok(data_type.clone()),
    }
}

/// Follow only the outermost alias of `data_type` to the primitive, collection,
/// function, struct or enum it names, leaving nested types (a list's element type, a
/// map's key and value types) as written. This is what a built-in method
/// signature is instantiated from: `first()` on a `List of Name` returns
/// `Name`, not the type `Name` stands for, so `Name`'s methods stay callable
/// on the result.
pub(crate) fn resolve_head(
    data_type: &DataType,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    let mut current = data_type.clone();
    let mut lookup_scope = scope;
    let mut trail: Vec<String> = Vec::new();
    while let DataType::TypeRef(name) = &current {
        if trail.contains(name) {
            trail.push(name.clone());
            return Err(CompileError::typecheck(
                &format!("type alias cycle: {}", trail.join(" -> ")),
                Span::NONE,
            ));
        }
        let Some((defining_scope, target)) = symbols.lookup_type_with_scope(name, lookup_scope)
        else {
            return Err(CompileError::name(
                &format!("Unknown type: {name}"),
                Span::NONE,
            ));
        };
        if matches!(target, DataType::Struct(_) | DataType::Enum(_)) {
            return Ok(target);
        }
        trail.push(name.clone());
        current = target;
        lookup_scope = defining_scope;
    }
    Ok(current)
}

// ============================================================================
// Type compatibility
// ============================================================================

/// Whether a value of (resolved) type `actual` may be used where `expected` is
/// required. Both sides must already be resolved (see [`resolve_type`]).
///
/// Types are compared structurally, except structs, which are nominal: two
/// struct types are the same only if they have the same name. `Int` and `Flt`
/// are distinct — they mix only inside arithmetic and comparison operators.
/// `Unsolved` is compatible with nothing.
pub(crate) fn types_compatible(expected: &DataType, actual: &DataType) -> bool {
    match (expected, actual) {
        (DataType::Int, DataType::IntSubset(_)) => true,
        (DataType::IntSubset(a), DataType::IntSubset(b)) => b.is_subset(a),
        (DataType::Set { element_type: a }, DataType::Set { element_type: b }) => {
            types_compatible(a, b)
        }
        (DataType::Int, DataType::Int)
        | (DataType::Flt, DataType::Flt)
        | (DataType::Str, DataType::Str)
        | (DataType::Bool, DataType::Bool)
        | (DataType::Range, DataType::Range)
        | (DataType::Unit, DataType::Unit) => true,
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
        (DataType::Struct(d1), DataType::Struct(d2)) => d1.name == d2.name,
        (DataType::Enum(d1), DataType::Enum(d2)) => d1.name == d2.name,
        // An unresolved reference can only be a struct name (aliases resolve
        // away); compare it by name too.
        (DataType::TypeRef(n1), DataType::TypeRef(n2)) => n1 == n2,
        (DataType::TypeRef(name), DataType::Struct(def))
        | (DataType::Struct(def), DataType::TypeRef(name)) => *name == def.name,
        (DataType::TypeRef(name), DataType::Enum(def))
        | (DataType::Enum(def), DataType::TypeRef(name)) => *name == def.name,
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
                    .all(|(a, b)| a.name == b.name && types_compatible(&b.data_type, &a.data_type))
                && types_compatible(r1, r2)
        }
        _ => false,
    }
}

/// Resolve both types and require `actual` to be usable as `expected`;
/// otherwise report `"{context}: expected E, got A"` at `span`, naming the
/// types as written (aliases by name).
pub(crate) fn check_compatible(
    expected: &DataType,
    actual: &DataType,
    symbols: &SymbolTable,
    scope: usize,
    span: Span,
    context: &str,
) -> Result<(), CompileError> {
    let resolved_expected = resolve_type(expected, symbols, scope).map_err(|e| e.or_span(span))?;
    let resolved_actual = resolve_type(actual, symbols, scope).map_err(|e| e.or_span(span))?;
    if types_compatible(&resolved_expected, &resolved_actual) {
        Ok(())
    } else {
        Err(CompileError::typecheck(
            &format!("{context}: expected {expected}, got {actual}"),
            span,
        ))
    }
}

// ============================================================================
// Method namespaces
// ============================================================================

/// The names a value of `data_type` looks its methods up under, most specific
/// first: an alias by its name, then each alias it chains through, then the
/// built-in namespace of the underlying type (`Str`, `List`, `Map`, ...). A
/// struct has just its own name. Method `m` on a value of type `T` is
/// `"{namespace}.m"` for the first namespace that defines it.
///
/// Types without methods (`Unit`, functions) yield an empty list.
pub(crate) fn method_namespace(
    data_type: &DataType,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<Vec<String>, CompileError> {
    let mut names = Vec::new();
    let mut current = data_type.clone();
    let mut lookup_scope = scope;
    loop {
        match current {
            DataType::TypeRef(name) => {
                if names.contains(&name) {
                    return Err(CompileError::typecheck(
                        &format!("type alias cycle: {} -> {name}", names.join(" -> ")),
                        Span::NONE,
                    ));
                }
                let Some((defining_scope, target)) =
                    symbols.lookup_type_with_scope(&name, lookup_scope)
                else {
                    return Err(CompileError::name(
                        &format!("Unknown type: {name}"),
                        Span::NONE,
                    ));
                };
                names.push(name);
                if matches!(target, DataType::Struct(_) | DataType::Enum(_)) {
                    return Ok(names);
                }
                current = target;
                lookup_scope = defining_scope;
            }
            DataType::Struct(def) => {
                names.push(def.name.clone());
                return Ok(names);
            }
            DataType::Enum(def) => {
                names.push(def.name.clone());
                return Ok(names);
            }
            _ => {
                if let Some(builtin) = builtin_namespace(&current) {
                    names.push(builtin.to_string());
                }
                return Ok(names);
            }
        }
    }
}

/// The built-in method namespace of a primitive or collection type.
pub(crate) fn builtin_namespace(data_type: &DataType) -> Option<&'static str> {
    match data_type {
        DataType::Str => Some("Str"),
        DataType::Int | DataType::IntSubset(_) | DataType::IntConstraint(_) => Some("Int"),
        DataType::Flt => Some("Flt"),
        DataType::Bool => Some("Bool"),
        DataType::List { .. } => Some("List"),
        DataType::Set { .. } => Some("Set"),
        DataType::Map { .. } => Some("Map"),
        DataType::Range => Some("Range"),
        _ => None,
    }
}

/// The source spelling of an operator, for messages.
pub(crate) fn op_symbol(op: &Operator) -> &'static str {
    match op {
        Operator::Union => "union",
        Operator::Intersection => "intersection",
        Operator::Difference => "difference",
        Operator::In => "in",
        Operator::NotIn => "not in",
        Operator::Subset => "subset",
        Operator::ToSet => "set",
        Operator::Add => "+",
        Operator::Sub => "-",
        Operator::Mul => "*",
        Operator::Div => "/",
        Operator::Gt => ">",
        Operator::Lt => "<",
        Operator::Gte => ">=",
        Operator::Lte => "<=",
        Operator::Eq => "=",
        Operator::Neq => "<>",
        Operator::And => "and",
        Operator::Or => "or",
        Operator::Not => "not",
        Operator::Range => "..",
    }
}
