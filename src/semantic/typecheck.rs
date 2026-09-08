//! The checker: one walk over the AST that resolves names and computes types.
//!
//! [`Checker::check`] is the dispatcher; the typing rules live in the sibling
//! `typecheck_*` modules as `impl Checker` blocks, and declarations (types,
//! functions, method lookup) in `symbol_processing`. Nodes recurse back
//! through `check`, so no rule needs to know about any other.
//!
//! The checker runs in one of two modes:
//!
//! * **resolving** — the real analysis pass run by [`analyze`]: it holds the
//!   symbol table mutably, creates scopes, declares symbols, binds every
//!   `Variable`/`Call`/`MethodCall` to its symbol index and writes checked
//!   types back into the table and the AST.
//! * **resolved** — a read-only re-derivation over an already-analysed tree
//!   (used by [`super::determine_type_with_symbols`] for the backends): the
//!   recorded indices and scopes are used as they are and nothing is written.
//!
//! Errors are collected per statement: a failing statement is reported and
//! the next one is checked. A use of a symbol whose definition failed
//! produces a *silent* error, so one mistake is reported once.

use std::collections::HashSet;

use super::symbol_processing::Signature;
use super::{check_compatible, method_namespace, resolve_head, resolve_type, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, LiteralData, Span};

/// Run semantic analysis on a whole program: name resolution, type checking,
/// and recording of every checked type in the symbol table and the AST.
///
/// Every error found is returned, in source order. On success no `Unsolved`
/// type remains anywhere the backends read from.
pub fn analyze(program: &mut Expr, symbols: &mut SymbolTable) -> Result<(), Vec<CompileError>> {
    let mut errors = Vec::new();
    if let Err(err) = symbols.add_builtins() {
        errors.push(err);
    }
    // Only the symbols this pass adds are audited: in a REPL the table may
    // still hold the placeholder of an earlier statement that failed.
    let before = symbols.checkpoint();

    let mut checker = Checker::resolving(symbols);
    checker.check_statement(program, 0);
    errors.append(&mut checker.errors);

    if errors.is_empty() {
        audit_expr(program, &mut errors);
        for (name, span) in symbols.unresolved_symbols_since(&before) {
            errors.push(CompileError::internal(
                &format!("unresolved type for '{name}'"),
                span,
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        // Type definitions are checked before the statements around them;
        // put everything back in source order (stable, so ties keep the
        // order they were found in).
        errors.sort_by_key(|e| e.span().start());
        Err(errors)
    }
}

/// Whether a type still contains an `Unsolved` component.
pub(crate) fn contains_unsolved(data_type: &DataType) -> bool {
    match data_type {
        DataType::Unsolved => true,
        DataType::List { element_type } => contains_unsolved(element_type),
        DataType::Map {
            key_type,
            value_type,
        } => contains_unsolved(key_type) || contains_unsolved(value_type),
        DataType::Fn {
            params,
            return_type,
        } => {
            params.iter().any(|p| contains_unsolved(&p.data_type)) || contains_unsolved(return_type)
        }
        DataType::Struct(def) => def.fields.iter().any(|p| contains_unsolved(&p.data_type)),
        DataType::Enum(def) => def
            .variants
            .iter()
            .flat_map(|v| &v.fields)
            .any(|p| contains_unsolved(&p.data_type)),
        _ => false,
    }
}

/// After a successful pass, no `Let`, `ListLiteral` or `MapLiteral` may be
/// left without a type; that would be a bug in the analyser, not the program.
fn audit_expr(expr: &Expr, errors: &mut Vec<CompileError>) {
    match expr {
        Expr::Let {
            var_name,
            data_type,
            value,
            span,
            ..
        } => {
            if contains_unsolved(data_type) {
                errors.push(CompileError::internal(
                    &format!("unresolved type for '{var_name}'"),
                    *span,
                ));
            }
            audit_expr(value, errors);
        }
        Expr::ListLiteral {
            data_type,
            data,
            span,
        } => {
            if contains_unsolved(data_type) {
                errors.push(CompileError::internal(
                    "unresolved element type for list literal",
                    *span,
                ));
            }
            data.iter().for_each(|e| audit_expr(e, errors));
        }
        Expr::MapLiteral {
            key_type,
            value_type,
            data,
            span,
        } => {
            if contains_unsolved(key_type) || contains_unsolved(value_type) {
                errors.push(CompileError::internal(
                    "unresolved key or value type for map literal",
                    *span,
                ));
            }
            data.iter().for_each(|(_, e)| audit_expr(e, errors));
        }
        Expr::Program { body, .. } | Expr::Block { body, .. } | Expr::Output { data: body, .. } => {
            body.iter().for_each(|e| audit_expr(e, errors));
        }
        Expr::BinaryExpr { left, right, .. } => {
            audit_expr(left, errors);
            audit_expr(right, errors);
        }
        Expr::UnaryExpr { expr, .. } | Expr::Len { expr, .. } | Expr::FieldAccess { expr, .. } => {
            audit_expr(expr, errors);
        }
        Expr::Assign { value, .. } => audit_expr(value, errors),
        Expr::FieldAssign { expr, value, .. } => {
            audit_expr(expr, errors);
            audit_expr(value, errors);
        }
        Expr::Index { expr, index, .. } => {
            audit_expr(expr, errors);
            audit_expr(index, errors);
        }
        Expr::If {
            cond,
            then,
            final_else,
            ..
        } => {
            audit_expr(cond, errors);
            audit_expr(then, errors);
            audit_expr(final_else, errors);
        }
        Expr::While { cond, body, .. } => {
            audit_expr(cond, errors);
            audit_expr(body, errors);
        }
        Expr::For { source, body, .. } => {
            audit_expr(source, errors);
            audit_expr(body, errors);
        }
        Expr::Call { args, .. } => args.iter().for_each(|a| audit_expr(&a.value, errors)),
        Expr::MethodCall { receiver, args, .. } => {
            audit_expr(receiver, errors);
            args.iter().for_each(|a| audit_expr(&a.value, errors));
        }
        Expr::Lambda { value, .. } => audit_expr(&value.body, errors),
        Expr::DefineFunction { value, .. } => audit_expr(value, errors),
        Expr::StructLiteral { fields, .. } => {
            fields.iter().for_each(|(_, e)| audit_expr(e, errors))
        }
        Expr::EnumLiteral { fields, .. } => fields.iter().for_each(|(_, e)| audit_expr(e, errors)),
        Expr::Match { value, arms, .. } => {
            audit_expr(value, errors);
            arms.iter().for_each(|arm| audit_expr(&arm.body, errors));
        }
        Expr::DefineType { .. } | Expr::Literal { .. } | Expr::Variable { .. } | Expr::Unit => {}
    }
}

/// The symbol table as the checker holds it: mutably while resolving,
/// shared while re-deriving types read-only.
enum Symbols<'a> {
    Shared(&'a SymbolTable),
    Mut(&'a mut SymbolTable),
}

pub(crate) struct Checker<'a> {
    pub(crate) refinements: Vec<((usize, usize), crate::sets::IntSet)>,
    symbols: Symbols<'a>,
    /// Errors reported so far, in the order found.
    pub(crate) errors: Vec<CompileError>,
    /// Scopes of the lambdas enclosing the node being checked, innermost
    /// last. A reference to a symbol outside the innermost one is a capture.
    lambda_stack: Vec<usize>,
    /// Symbols whose definition failed; references to them are silent errors.
    poisoned: HashSet<(usize, usize)>,
    /// Type definitions that failed, as `(defining scope, name)`.
    poisoned_types: HashSet<(usize, String)>,
}

impl<'a> Checker<'a> {
    /// A checker for the analysis pass: it resolves names and records types.
    pub(crate) fn resolving(symbols: &'a mut SymbolTable) -> Self {
        Self::new(Symbols::Mut(symbols))
    }

    /// A read-only checker over an already-analysed tree.
    pub(crate) fn resolved(symbols: &'a SymbolTable) -> Self {
        Self::new(Symbols::Shared(symbols))
    }

    fn new(symbols: Symbols<'a>) -> Self {
        Self {
            refinements: Vec::new(),
            symbols,
            errors: Vec::new(),
            lambda_stack: Vec::new(),
            poisoned: HashSet::new(),
            poisoned_types: HashSet::new(),
        }
    }

    pub(crate) fn is_resolving(&self) -> bool {
        matches!(self.symbols, Symbols::Mut(_))
    }

    pub(crate) fn symbols(&self) -> &SymbolTable {
        match &self.symbols {
            Symbols::Shared(s) => s,
            Symbols::Mut(s) => s,
        }
    }

    /// The table for writing; `None` in read-only mode.
    pub(crate) fn symbols_mut(&mut self) -> Option<&mut SymbolTable> {
        match &mut self.symbols {
            Symbols::Shared(_) => None,
            Symbols::Mut(s) => Some(s),
        }
    }

    /// Record an error, unless it is the silent consequence of one already
    /// recorded.
    pub(crate) fn report(&mut self, error: CompileError) {
        if !error.is_silent() {
            self.errors.push(error);
        }
    }

    pub(crate) fn poison(&mut self, index: (usize, usize)) {
        self.poisoned.insert(index);
    }

    pub(crate) fn is_poisoned(&self, index: &(usize, usize)) -> bool {
        self.poisoned.contains(index)
    }

    pub(crate) fn poison_type(&mut self, scope: usize, name: &str) {
        self.poisoned_types.insert((scope, name.to_string()));
    }

    /// Whether `data_type` mentions a type whose definition failed.
    pub(crate) fn mentions_poisoned_type(&self, data_type: &DataType, scope: usize) -> bool {
        if self.poisoned_types.is_empty() {
            return false;
        }
        match data_type {
            DataType::TypeRef(name) => self
                .symbols()
                .lookup_type_with_scope(name, scope)
                .is_some_and(|(defining_scope, _)| {
                    self.poisoned_types
                        .contains(&(defining_scope, name.clone()))
                }),
            DataType::List { element_type } => self.mentions_poisoned_type(element_type, scope),
            DataType::Map {
                key_type,
                value_type,
            } => {
                self.mentions_poisoned_type(key_type, scope)
                    || self.mentions_poisoned_type(value_type, scope)
            }
            DataType::Fn {
                params,
                return_type,
            } => {
                params
                    .iter()
                    .any(|p| self.mentions_poisoned_type(&p.data_type, scope))
                    || self.mentions_poisoned_type(return_type, scope)
            }
            DataType::Struct(def) => def
                .fields
                .iter()
                .any(|p| self.mentions_poisoned_type(&p.data_type, scope)),
            DataType::Enum(def) => def
                .variants
                .iter()
                .flat_map(|v| &v.fields)
                .any(|p| self.mentions_poisoned_type(&p.data_type, scope)),
            _ => false,
        }
    }

    /// Run `f` in `scope`; in read-only mode, where the backends query with
    /// scope 0, retry every scope innermost-first before giving up so that
    /// types defined inside blocks still resolve.
    fn with_scope_fallback<T>(
        &self,
        scope: usize,
        f: impl Fn(usize) -> Result<T, CompileError>,
    ) -> Result<T, CompileError> {
        match f(scope) {
            Ok(value) => Ok(value),
            Err(err) if !self.is_resolving() => {
                for s in (0..self.symbols().scope_count()).rev() {
                    if s != scope {
                        if let Ok(value) = f(s) {
                            return Ok(value);
                        }
                    }
                }
                Err(err)
            }
            Err(err) => Err(err),
        }
    }

    /// [`resolve_type`] for this checker: silent for poisoned types, and
    /// located at `span`.
    pub(crate) fn resolve(
        &self,
        data_type: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<DataType, CompileError> {
        if self.mentions_poisoned_type(data_type, scope) {
            return Err(CompileError::silent());
        }
        self.with_scope_fallback(scope, |s| resolve_type(data_type, self.symbols(), s))
            .map_err(|e| e.or_span(span))
    }

    /// [`resolve_head`] for this checker: the outermost alias of `data_type`
    /// followed to the collection or primitive it names, nested types kept as
    /// written.
    pub(crate) fn resolve_head(
        &self,
        data_type: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<DataType, CompileError> {
        if self.mentions_poisoned_type(data_type, scope) {
            return Err(CompileError::silent());
        }
        self.with_scope_fallback(scope, |s| resolve_head(data_type, self.symbols(), s))
            .map_err(|e| e.or_span(span))
    }

    /// [`check_compatible`] for this checker: silent for poisoned types.
    pub(crate) fn compatible(
        &self,
        expected: &DataType,
        actual: &DataType,
        scope: usize,
        span: Span,
        context: &str,
    ) -> Result<(), CompileError> {
        if self.mentions_poisoned_type(expected, scope)
            || self.mentions_poisoned_type(actual, scope)
        {
            return Err(CompileError::silent());
        }
        self.with_scope_fallback(scope, |s| {
            check_compatible(expected, actual, self.symbols(), s, span, context)
        })
    }

    /// [`method_namespace`] for this checker.
    pub(crate) fn namespaces(
        &self,
        data_type: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<Vec<String>, CompileError> {
        if self.mentions_poisoned_type(data_type, scope) {
            return Err(CompileError::silent());
        }
        self.with_scope_fallback(scope, |s| method_namespace(data_type, self.symbols(), s))
            .map_err(|e| e.or_span(span))
    }

    /// The checked type of a variable or function symbol.
    pub(crate) fn symbol_type(
        &self,
        index: &(usize, usize),
        name: &str,
        span: Span,
    ) -> Result<DataType, CompileError> {
        if let Some((_, values)) = self
            .refinements
            .iter()
            .rev()
            .find(|(slot, _)| slot == index)
        {
            return Ok(DataType::IntSubset(values.clone()));
        }
        if self.is_poisoned(index) {
            return Err(CompileError::silent());
        }
        match self.symbols().get_symbol_type(index) {
            Some(DataType::Unsolved) | None => Err(CompileError::internal(
                &format!("unresolved type for '{name}'"),
                span,
            )),
            Some(data_type) => Ok(data_type),
        }
    }

    /// Enforce the closure rule at a reference to symbol `index`: a closure
    /// may capture only immutable bindings. A reference is a capture when the
    /// symbol lives outside the innermost enclosing lambda's scope subtree.
    pub(crate) fn check_capture(
        &self,
        index: &(usize, usize),
        name: &str,
        span: Span,
    ) -> Result<(), CompileError> {
        let Some(&lambda_scope) = self.lambda_stack.last() else {
            return Ok(());
        };
        if self.symbols().scope_is_within(index.0, lambda_scope) {
            return Ok(());
        }
        if self.symbols().is_mutable(index) {
            return Err(CompileError::typecheck(
                &format!(
                    "cannot capture mutable variable '{name}' in a closure; \
                     copy it into an immutable `let` first"
                ),
                span,
            ));
        }
        Ok(())
    }

    /// Check `body` with `scope` as the lambda's own scope, so references
    /// inside it are classified as captures or not.
    pub(crate) fn in_lambda(
        &mut self,
        scope: usize,
        body: &mut Expr,
    ) -> Result<DataType, CompileError> {
        self.lambda_stack.push(scope);
        let result = self.check(body, scope);
        self.lambda_stack.pop();
        result
    }

    /// The signature of the function or method at `index`.
    pub(crate) fn signature_at(
        &self,
        index: &(usize, usize),
        name: &str,
        span: Span,
    ) -> Result<Signature, CompileError> {
        if self.is_poisoned(index) {
            return Err(CompileError::silent());
        }
        let func = match self.symbols().get_symbol_value(index) {
            Some(Expr::Lambda { value, .. }) => value,
            Some(Expr::DefineFunction { value, .. }) => match value.as_ref() {
                Expr::Lambda { value, .. } => value,
                _ => {
                    return Err(CompileError::internal(
                        &format!("'{name}' is not a function"),
                        span,
                    ))
                }
            },
            _ => {
                return Err(CompileError::internal(
                    &format!("'{name}' is not a function"),
                    span,
                ))
            }
        };
        Ok(Signature::of(func))
    }

    // ------------------------------------------------------------------
    // Statements and bodies
    // ------------------------------------------------------------------

    /// Check one statement; its error, if any, is reported here and the
    /// statement's type is `None`.
    pub(crate) fn check_statement(&mut self, stmt: &mut Expr, scope: usize) -> Option<DataType> {
        let span = stmt.span();
        match self.check(stmt, scope) {
            Ok(data_type) => Some(data_type),
            Err(err) => {
                self.report(err.or_span(span));
                None
            }
        }
    }

    /// The statements of a block or program, in `scope`: type definitions
    /// first (so they may be used anywhere in the body), then the rest in
    /// order. Every statement but the last is checked independently; the
    /// last one's type is the body's type and its error propagates.
    pub(crate) fn check_body(
        &mut self,
        body: &mut [Expr],
        scope: usize,
    ) -> Result<DataType, CompileError> {
        self.define_types(body, scope);
        let Some((last, rest)) = body.split_last_mut() else {
            return Ok(DataType::Unit);
        };
        for stmt in rest {
            if !matches!(stmt, Expr::DefineType { .. }) {
                self.check_statement(stmt, scope);
            }
        }
        if matches!(last, Expr::DefineType { .. }) {
            return Ok(DataType::Unit);
        }
        let span = last.span();
        self.check(last, scope).map_err(|e| e.or_span(span))
    }

    /// The program root: like a block in scope 0, except that every
    /// statement — the last included — is reported independently, and the
    /// program's type is that of its last statement.
    fn program(
        &mut self,
        body: &mut [Expr],
        environment: &mut usize,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        if self.is_resolving() {
            *environment = scope;
        }
        self.define_types(body, scope);
        let mut last = DataType::Unit;
        for stmt in body.iter_mut() {
            last = if matches!(stmt, Expr::DefineType { .. }) {
                DataType::Unit
            } else {
                self.check_statement(stmt, scope).unwrap_or(DataType::Unit)
            };
        }
        Ok(last)
    }

    /// `{ a; b; c }` — a new scope; the block's type is `c`'s.
    fn block(
        &mut self,
        body: &mut [Expr],
        environment: &mut usize,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let env = match self.symbols_mut() {
            Some(symbols) => {
                let env = symbols.create_scope(Some(scope));
                *environment = env;
                env
            }
            None => *environment,
        };
        self.check_body(body, env)
    }

    // ------------------------------------------------------------------
    // Dispatcher
    // ------------------------------------------------------------------

    /// Resolve and type `expr` in `scope`.
    pub(crate) fn check(
        &mut self,
        expr: &mut Expr,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        if self.is_resolving() {
            self.rewrite_enum_constructor(expr, scope)?;
            if let Expr::Variable { name, span, .. } = expr {
                if self
                    .symbols()
                    .find_index_reachable_from(name, scope)
                    .is_none()
                    && self.symbols().lookup_type(name, scope).is_some()
                {
                    if let DataType::IntSubset(s) =
                        self.resolve(&DataType::TypeRef(name.clone()), scope, *span)?
                    {
                        *expr = super::set_checking::domain_expression(&s, *span);
                    }
                }
            }
        }
        match expr {
            Expr::Literal { value, .. } => Ok(literal_type(value)),
            Expr::For {
                name,
                source,
                body,
                index,
                element_type,
                span,
            } => self.for_expr(name, source, body, index, element_type, *span, scope),
            Expr::Unit => Ok(DataType::Unit),

            Expr::Program {
                body, environment, ..
            } => self.program(body, environment, scope),
            Expr::Block {
                body, environment, ..
            } => self.block(body, environment, scope),
            // Registered by the enclosing body before its statements are
            // checked; the statement itself has no value.
            Expr::DefineType { .. } => Ok(DataType::Unit),

            Expr::Output { data, .. } => self.output(data, scope),
            Expr::Len { expr, .. } => self.len(expr, scope),
            Expr::BinaryExpr {
                left,
                op,
                right,
                span,
            } => self.binary_expr(left, op, right, *span, scope),
            Expr::UnaryExpr { op, expr, span } => self.unary_expr(op, expr, *span, scope),
            Expr::Variable { name, index, span } => self.variable(name, index, *span, scope),
            Expr::Let {
                var_name,
                index,
                data_type,
                value,
                mutable,
                span,
            } => self.let_expr(var_name, data_type, value, index, *mutable, *span, scope),
            Expr::Assign {
                name,
                value,
                index,
                span,
            } => self.assign(name, value, index, *span, scope),
            Expr::Index { expr, index, span } => self.index(expr, index, *span, scope),

            Expr::If {
                cond,
                then,
                final_else,
                span,
            } => self.if_expr(cond, then, final_else, *span, scope),
            Expr::While { cond, body, .. } => self.while_expr(cond, body, scope),

            Expr::ListLiteral {
                data_type,
                data,
                span,
            } => self.list_literal(data_type, data, *span, scope),
            Expr::MapLiteral {
                key_type,
                value_type,
                data,
                span,
            } => self.map_literal(key_type, value_type, data, *span, scope),

            Expr::Call { .. } => self.call(expr, scope),
            Expr::MethodCall {
                receiver,
                method_name,
                fn_index,
                args,
                span,
            } => self.method_call(receiver, method_name, fn_index, args, *span, scope),
            Expr::Lambda {
                value,
                environment,
                span,
            } => self.lambda(value, environment, *span, scope, false),
            Expr::DefineFunction {
                fn_name,
                index,
                value,
                span,
            } => self.define_function(fn_name, index, value, *span, scope),

            Expr::StructLiteral {
                type_name,
                fields,
                span,
            } => self.struct_literal(type_name, fields, *span, scope),
            Expr::EnumLiteral {
                type_name,
                variant_name,
                fields,
                span,
            } => self.enum_literal(type_name, variant_name, fields, *span, scope),
            Expr::Match { value, arms, span } => self.match_expr(value, arms, *span, scope),
            Expr::FieldAccess {
                expr,
                field_name,
                span,
            } => self.field_access(expr, field_name, *span, scope),
            Expr::FieldAssign {
                expr,
                field_name,
                value,
                index,
                span,
            } => self.field_assign(expr, field_name, value, index, *span, scope),
        }
    }
}

/// A literal's type is read straight off its payload.
pub(crate) fn literal_type(value: &LiteralData) -> DataType {
    match value {
        LiteralData::Int(_) => DataType::Int,
        LiteralData::Str(_) => DataType::Str,
        LiteralData::Flt(_) => DataType::Flt,
        LiteralData::Bool(_) => DataType::Bool,
    }
}

/// Where a "wrong type" error for a body points: the expression whose value
/// the body yields — the last expression of a block — rather than the whole
/// body.
pub(crate) fn result_span(body: &Expr) -> Span {
    match body {
        Expr::Block { body: stmts, .. } => match stmts.last() {
            Some(last) => result_span(last),
            None => body.span(),
        },
        _ => body.span(),
    }
}
