//! The tree-walking interpreter.
//!
//! It runs a tree that [`Expr::prepare`] has analysed: every name is bound
//! to a symbol index `(scope, slot)` and every type is known, so evaluation
//! never has to look anything up by name. Values are [`Value`]s; the
//! variables of each scope live in a [`Frame`] created when the scope is
//! entered (a block) or the function is called (its parameters and locals),
//! chained to the frame of the lexically enclosing scope. See `value.rs` for
//! how that gives lexical scoping, recursion and closures.
//!
//! The semantics implemented here are the ones pinned in `docs/SEMANTICS.md`.
//! A failure is a [`RuntimeError`] carrying the span of the expression that
//! failed; the interpreter prints nothing itself, the CLI reports it once.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::rc::Rc;

use crate::semantic::{analyze, offset_to_line_col, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, Function, KeyData, KeywordArg, Operator, Param, Span};
use crate::value::{self, Closure, Frame, StructValue, Value};

/// The deepest chain of Lift calls the interpreter allows. Past it a call
/// reports a runtime error instead of overflowing the Rust stack.
///
/// The CLI runs the interpreter on a 64 MB thread. The stack a Lift call
/// costs depends on how deeply the call sits in expressions and blocks, and
/// on the build: a debug build (whose frames are several times larger than
/// a release build's) was measured on that thread to overflow at a depth of
/// about 11,400 for a plain recursive function (`f(n)` calling `f(n - 1)`
/// inside an `if`, ~5.9 KB per call) and about 4,700 for a call nested in
/// a `let`, an inner block and an `if` (~14 KB per call). This limit keeps
/// even the nested shape under half the stack in a debug build.
pub const CALL_DEPTH_LIMIT: usize = 2_000;

/// A failure while running a program: the message and the source span of
/// the expression that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeError {
    pub message: String,
    pub span: Span,
}

impl RuntimeError {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }

    /// Render for humans as `Runtime error: line L, col C: message`,
    /// resolving the span against the source the program came from; the
    /// counterpart of [`CompileError::display_with_source`].
    pub fn display_with_source(&self, src: &str) -> String {
        let (line, col) = offset_to_line_col(src, self.span.start());
        format!("Runtime error: line {line}, col {col}: {}", self.message)
    }
}

/// The message alone; use [`RuntimeError::display_with_source`] to include
/// the position.
impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RuntimeError {}

impl Expr {
    /// Semantic analysis: resolve every name to its symbol-table index and
    /// type-check the tree, recording the checked types for the backends.
    /// Returns every error found, in source order.
    pub fn prepare(&mut self, symbols: &mut SymbolTable) -> Result<(), Vec<CompileError>> {
        analyze(self, symbols)
    }

    /// Run a prepared tree in a fresh [`Interpreter`] and return the value
    /// of its last expression (`Unit` for a statement).
    pub fn interpret(&self, symbols: &SymbolTable) -> Result<Value, RuntimeError> {
        Interpreter::new().run(self, symbols)
    }
}

/// The state that outlives one program run: the frame of the program scope.
/// A REPL keeps one interpreter for the whole session, so the variables and
/// functions of earlier statements stay defined.
#[derive(Debug)]
pub struct Interpreter {
    globals: Rc<Frame>,
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

impl Interpreter {
    pub fn new() -> Self {
        Self {
            globals: Frame::new(0, 0, None),
        }
    }

    /// Evaluate a prepared tree against `symbols` (the table it was prepared
    /// with) in the program scope.
    pub fn run(&mut self, expr: &Expr, symbols: &SymbolTable) -> Result<Value, RuntimeError> {
        self.globals.reserve(symbols.slot_count(0));
        let mut run = Run {
            symbols,
            depth: 0,
            functions: HashMap::new(),
        };
        run.eval(expr, &self.globals).map_err(|e| *e)
    }
}

/// Inside the evaluator errors are boxed, so that the `Result` every
/// evaluation step returns is the size of a `Value`. The stack the
/// evaluator uses per Lift call is what limits recursion depth (see
/// [`CALL_DEPTH_LIMIT`]), and the debug build keeps a separate temporary
/// for each of the dispatcher's arms.
type EvalResult = Result<Value, Box<RuntimeError>>;

fn err(message: impl Into<String>, span: Span) -> Box<RuntimeError> {
    Box::new(RuntimeError::new(message, span))
}

/// The evaluator for one run: the symbol table, the call depth, and the
/// functions materialised so far.
struct Run<'a> {
    symbols: &'a SymbolTable,
    /// Lift calls currently in progress.
    depth: usize,
    /// The function of each `Lambda` node evaluated in this run, keyed by the
    /// node's address (the tree is borrowed for the whole run, so addresses
    /// are stable). Evaluating the same lambda twice — a definition inside a
    /// recursive function, a lambda in a loop — then shares one copy of its
    /// body instead of cloning it each time.
    functions: HashMap<*const Function, Rc<Function>>,
}

impl Run<'_> {
    /// Evaluate `expr` in `frame`.
    ///
    /// This is a dispatcher: every arm with more than a local or two is a
    /// separate function, so that this frame — which sits on the Rust stack
    /// once per level of Lift expression nesting — stays small. In a debug
    /// build every arm's temporaries would otherwise add up in one frame,
    /// and the stack per Lift call decides how deep recursion can go (see
    /// [`CALL_DEPTH_LIMIT`]).
    fn eval(&mut self, expr: &Expr, frame: &Rc<Frame>) -> EvalResult {
        match expr {
            Expr::Literal { value, .. } => Ok(Value::from(value)),
            Expr::Unit | Expr::DefineType { .. } => Ok(Value::Unit),
            Expr::Variable { name, index, span } => load(frame, name, *index, *span),

            Expr::Program { body, .. } => self.eval_body(body, frame),
            Expr::Block {
                body, environment, ..
            } => self.eval_body(body, &self.new_frame(*environment, frame)),

            Expr::Let {
                var_name,
                index,
                value,
                span,
                ..
            } => self.eval_store(var_name, *index, value, *span, frame),
            Expr::Assign {
                name,
                value,
                index,
                span,
            } => self.eval_store(name, *index, value, *span, frame),

            Expr::BinaryExpr {
                left,
                op,
                right,
                span,
            } => self.eval_binary(left, op, right, *span, frame),
            Expr::UnaryExpr { op, expr, span } => self.eval_unary(op, expr, *span, frame),

            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                let branch = if self.eval_condition(cond, frame)? {
                    then
                } else {
                    final_else
                };
                self.eval_branch(branch, frame)
            }
            Expr::While { cond, body, .. } => self.eval_while(cond, body, frame),
            Expr::For {
                source,
                body,
                index,
                span,
                ..
            } => self.eval_for(source, body, *index, *span, frame),

            Expr::Output { data, .. } => self.eval_output(data, frame),
            Expr::Len { expr, span } => self.eval_len(expr, *span, frame),
            Expr::Index { expr, index, span } => self.eval_index(expr, index, *span, frame),

            Expr::ListLiteral { data, .. } => self.eval_list_literal(data, frame),
            Expr::MapLiteral { data, .. } => self.eval_map_literal(data, frame),

            Expr::StructLiteral {
                type_name, fields, ..
            } => self.eval_struct_literal(type_name, fields, frame),
            Expr::EnumLiteral {
                type_name,
                variant_name,
                fields,
                ..
            } => self.eval_enum_literal(type_name, variant_name, fields, frame),
            Expr::Match { value, arms, span } => self.eval_match(value, arms, *span, frame),
            Expr::FieldAccess {
                expr,
                field_name,
                span,
            } => self.eval_field_access(expr, field_name, *span, frame),
            Expr::FieldAssign {
                field_name,
                value,
                index,
                span,
                ..
            } => self.eval_field_assign(field_name, value, *index, *span, frame),

            Expr::Call {
                fn_name,
                index,
                args,
                span,
            } => self.call(*index, fn_name, None, args, *span, frame),
            Expr::MethodCall {
                receiver,
                method_name,
                fn_index,
                args,
                span,
            } => {
                let receiver = self.eval(receiver, frame)?;
                self.call(*fn_index, method_name, Some(receiver), args, *span, frame)
            }
            Expr::DefineFunction {
                fn_name,
                index,
                value,
                span,
            } => self.eval_define_function(fn_name, *index, value, *span, frame),
            Expr::Lambda {
                value, environment, ..
            } => Ok(Value::Fn(self.closure(value, *environment, frame))),
        }
    }

    /// Evaluate a function body or an `if` branch. The grammar makes both
    /// blocks, so their scope is entered here directly rather than through
    /// another `eval` dispatch: one fewer, and the widest, frame on the
    /// stack for every level of recursion.
    fn eval_branch(&mut self, expr: &Expr, frame: &Rc<Frame>) -> EvalResult {
        match expr {
            Expr::Block {
                body, environment, ..
            } => self.eval_body(body, &self.new_frame(*environment, frame)),
            other => self.eval(other, frame),
        }
    }

    fn eval_while(&mut self, cond: &Expr, body: &Expr, frame: &Rc<Frame>) -> EvalResult {
        while self.eval_condition(cond, frame)? {
            self.eval(body, frame)?;
        }
        Ok(Value::Unit)
    }

    fn eval_len(&mut self, expr: &Expr, span: Span, frame: &Rc<Frame>) -> EvalResult {
        let value = self.eval(expr, frame)?;
        value::len(&value)
            .map(Value::Int)
            .map_err(|message| err(message, span))
    }

    fn eval_index(
        &mut self,
        expr: &Expr,
        index: &Expr,
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let container = self.eval(expr, frame)?;
        let key = self.eval(index, frame)?;
        value::index(&container, &key).map_err(|message| err(message, span))
    }

    fn eval_list_literal(&mut self, data: &[Expr], frame: &Rc<Frame>) -> EvalResult {
        let items = data
            .iter()
            .map(|item| self.eval(item, frame))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Value::list(items))
    }

    fn eval_map_literal(&mut self, data: &[(KeyData, Expr)], frame: &Rc<Frame>) -> EvalResult {
        let mut entries = BTreeMap::new();
        for (key, value) in data {
            entries.insert(key.clone(), self.eval(value, frame)?);
        }
        Ok(Value::Map(Rc::new(entries)))
    }

    fn eval_field_access(
        &mut self,
        expr: &Expr,
        field_name: &str,
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        match self.eval(expr, frame)? {
            Value::Struct(s) => s.get(field_name).ok_or_else(|| {
                err(
                    format!(
                        "internal error: struct '{}' has no field '{field_name}'",
                        s.type_name
                    ),
                    span,
                )
            }),
            other => Err(err(
                format!(
                    "internal error: cannot access field '{field_name}' on a {}",
                    other.kind()
                ),
                span,
            )),
        }
    }

    /// `function f(...) { ... }`: store a closure over the current frame in
    /// the function's slot. Recursive calls find it there through the chain.
    fn eval_define_function(
        &mut self,
        fn_name: &str,
        index: (usize, usize),
        value: &Expr,
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let Expr::Lambda {
            value: func,
            environment,
            ..
        } = value
        else {
            return Err(err(
                format!("internal error: function '{fn_name}' has no lambda body"),
                span,
            ));
        };
        let closure = self.closure(func, *environment, frame);
        self.store(fn_name, index, Value::Fn(closure), span, frame)?;
        Ok(Value::Unit)
    }

    /// A frame for `scope`, nested in `parent`, sized for the scope's symbols.
    fn new_frame(&self, scope: usize, parent: &Rc<Frame>) -> Rc<Frame> {
        Frame::new(
            scope,
            self.symbols.slot_count(scope),
            Some(Rc::clone(parent)),
        )
    }

    /// The statements of a program or block, in `frame`; the value is the
    /// last one's (`Unit` when there is none).
    fn eval_body(&mut self, body: &[Expr], frame: &Rc<Frame>) -> EvalResult {
        let mut last = Value::Unit;
        for stmt in body {
            last = self.eval(stmt, frame)?;
        }
        Ok(last)
    }

    fn eval_condition(
        &mut self,
        cond: &Expr,
        frame: &Rc<Frame>,
    ) -> Result<bool, Box<RuntimeError>> {
        match self.eval(cond, frame)? {
            Value::Bool(b) => Ok(b),
            other => Err(err(
                format!(
                    "internal error: condition must be a Bool, got {}",
                    other.kind()
                ),
                cond.span(),
            )),
        }
    }

    /// `let x = v` and `x := v`: evaluate, then store. Both have no value.
    fn eval_store(
        &mut self,
        name: &str,
        index: (usize, usize),
        value: &Expr,
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let value = self.eval(value, frame)?;
        self.store(name, index, value, span, frame)?;
        Ok(Value::Unit)
    }

    fn store(
        &self,
        name: &str,
        index: (usize, usize),
        value: Value,
        span: Span,
        frame: &Rc<Frame>,
    ) -> Result<(), Box<RuntimeError>> {
        if frame.set(index, value) {
            Ok(())
        } else {
            Err(err(
                format!("internal error: no frame for the scope of '{name}'"),
                span,
            ))
        }
    }

    /// `and` and `or` short-circuit; every other operator evaluates both
    /// operands, left first, and applies [`value::binary_op`].
    fn eval_binary(
        &mut self,
        left: &Expr,
        op: &Operator,
        right: &Expr,
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        match op {
            Operator::And => {
                if !self.eval_condition(left, frame)? {
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(self.eval_condition(right, frame)?))
            }
            Operator::Or => {
                if self.eval_condition(left, frame)? {
                    return Ok(Value::Bool(true));
                }
                Ok(Value::Bool(self.eval_condition(right, frame)?))
            }
            _ => {
                let l = self.eval(left, frame)?;
                let r = self.eval(right, frame)?;
                value::binary_op(op, &l, &r).map_err(|message| err(message, span))
            }
        }
    }

    fn eval_unary(
        &mut self,
        op: &Operator,
        expr: &Expr,
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        match op {
            Operator::Not => Ok(Value::Bool(!self.eval_condition(expr, frame)?)),
            Operator::ToSet => {
                let v = self.eval(expr, frame)?;
                if matches!(v, Value::Set(_)) {
                    return Ok(v);
                }
                let ty =
                    crate::semantic::determine_type_with_symbols(expr, self.symbols, frame.scope())
                        .and_then(|t| {
                            crate::semantic::resolve_type(&t, self.symbols, frame.scope()).ok()
                        });
                let element = match &ty {
                    Some(crate::syntax::DataType::List { element_type }) => Some(&**element_type),
                    _ => None,
                };
                crate::value::to_set(&v, element)
                    .map(|s| Value::Set(Rc::new(s)))
                    .map_err(|e| err(e, span))
            }
            other => Err(err(
                format!(
                    "internal error: `{}` is not a unary operator",
                    crate::semantic::op_symbol(other)
                ),
                span,
            )),
        }
    }

    fn eval_for(
        &mut self,
        source: &Expr,
        body: &Expr,
        index: (usize, usize),
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let source = self.eval(source, frame)?;
        let items: Box<dyn Iterator<Item = Value> + '_> = match &source {
            Value::List(xs) => Box::new(xs.iter().cloned()),
            Value::Map(m) => Box::new(m.keys().map(Value::from)),
            Value::Range(a, b) => Box::new((*a..=*b).map(Value::Int)),
            Value::Set(s) => match &**s {
                crate::sets::SetValue::Int(s) => {
                    Box::new(s.0.iter().flat_map(|&(a, b)| a..=b).map(Value::Int))
                }
                crate::sets::SetValue::Str(s) => Box::new(s.iter().map(|s| Value::from(s.clone()))),
                crate::sets::SetValue::Bool(s) => Box::new(s.iter().map(|&b| Value::Bool(b))),
            },
            _ => return Err(err("for requires a collection", span)),
        };
        for item in items {
            let iteration = self.new_frame(index.0, frame);
            iteration.set_slot(index.1, item);
            self.eval(body, &iteration)?;
        }
        Ok(Value::Unit)
    }

    /// `output(a, b, ...)`: each value is printed as soon as it is evaluated,
    /// so anything before a failing argument still appears.
    ///
    /// Values are separated by single spaces and the line ends with a
    /// newline (docs/SEMANTICS.md); the JIT runtime prints the same bytes.
    fn eval_output(&mut self, data: &[Expr], frame: &Rc<Frame>) -> EvalResult {
        for (i, expr) in data.iter().enumerate() {
            let value = self.eval(expr, frame)?;
            write_stdout(|out| {
                if i > 0 {
                    write!(out, " ")?;
                }
                write!(out, "{value}")
            });
        }
        write_stdout(|out| writeln!(out));
        Ok(Value::Unit)
    }

    /// A struct literal: the field values are evaluated in source order and
    /// stored in the order the type declares its fields.
    fn eval_struct_literal(
        &mut self,
        type_name: &str,
        fields: &[(String, Expr)],
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let mut values: Vec<(Rc<str>, Value)> = Vec::with_capacity(fields.len());
        for (name, expr) in fields {
            values.push((name.as_str().into(), self.eval(expr, frame)?));
        }
        if let Some(DataType::Struct(def)) = self.symbols.lookup_type(type_name, frame.scope()) {
            let declared: Vec<&str> = def.fields.iter().map(|p| p.name.as_str()).collect();
            values.sort_by_key(|(name, _)| declared.iter().position(|d| *d == &**name));
        }
        Ok(Value::Struct(Rc::new(StructValue::new(type_name, values))))
    }

    fn eval_enum_literal(
        &mut self,
        type_name: &str,
        variant_name: &str,
        fields: &[(String, Expr)],
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let mut values: Vec<(Rc<str>, Value)> = Vec::with_capacity(fields.len());
        for (name, expr) in fields {
            values.push((name.as_str().into(), self.eval(expr, frame)?));
        }
        let resolved = crate::semantic::resolve_type(
            &DataType::TypeRef(type_name.to_string()),
            self.symbols,
            frame.scope(),
        )
        .ok();
        if let Some(DataType::Enum(def)) = &resolved {
            if let Some(variant) = def.variants.iter().find(|v| v.name == variant_name) {
                let declared: Vec<&str> = variant.fields.iter().map(|p| p.name.as_str()).collect();
                values.sort_by_key(|(name, _)| declared.iter().position(|d| *d == &**name));
            }
        }
        let canonical = match &resolved {
            Some(DataType::Enum(def)) => def.name.as_str(),
            _ => type_name,
        };
        Ok(Value::Struct(Rc::new(StructValue::new(
            &format!("{canonical}.{variant_name}"),
            values,
        ))))
    }

    fn eval_match(
        &mut self,
        value: &Expr,
        arms: &[crate::syntax::MatchArm],
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let Value::Struct(value) = self.eval(value, frame)? else {
            return Err(err("internal error: match value is not an enum", span));
        };
        let variant = value
            .type_name
            .rsplit_once('.')
            .map(|(_, variant)| variant)
            .unwrap_or(&value.type_name);
        let arm = arms
            .iter()
            .find(|arm| arm.variant_name == variant)
            .ok_or_else(|| err("internal error: exhaustive match has no selected arm", span))?;
        let payloads: Vec<Value> = value
            .fields
            .borrow()
            .iter()
            .map(|(_, value)| value.clone())
            .collect();
        let arm_frame = self.new_frame(arm.environment, frame);
        for (index, payload) in arm.indexes.iter().zip(payloads) {
            arm_frame.set_slot(index.1, payload);
        }
        self.eval(&arm.body, &arm_frame)
    }

    /// `s.field := v`: mutate the struct the variable at `index` holds, in
    /// place, so every binding sharing it sees the new value.
    fn eval_field_assign(
        &mut self,
        field_name: &str,
        value: &Expr,
        index: (usize, usize),
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let value = self.eval(value, frame)?;
        match frame.get(index) {
            Some(Value::Struct(s)) => {
                if s.set(field_name, value) {
                    Ok(Value::Unit)
                } else {
                    Err(err(
                        format!(
                            "internal error: struct '{}' has no field '{field_name}'",
                            s.type_name
                        ),
                        span,
                    ))
                }
            }
            Some(other) => Err(err(
                format!(
                    "internal error: cannot assign field '{field_name}' of a {}",
                    other.kind()
                ),
                span,
            )),
            None => Err(err(
                "internal error: field assignment target has no value",
                span,
            )),
        }
    }

    // ------------------------------------------------------------------
    // Functions
    // ------------------------------------------------------------------

    /// The closure for a lambda evaluated in `env`.
    fn closure(&mut self, func: &Function, scope: usize, env: &Rc<Frame>) -> Rc<Closure> {
        let func = self
            .functions
            .entry(func as *const Function)
            .or_insert_with(|| Rc::new(func.clone()));
        Rc::new(Closure {
            func: Rc::clone(func),
            scope,
            env: Rc::clone(env),
        })
    }

    /// Call the function or method at `index` — a built-in method, a declared
    /// function or method, or a function value held by a variable — with
    /// `args`. `receiver` is the already evaluated value of `self` for a
    /// method called with dot syntax; in a UFCS call it is the argument
    /// named `self`.
    ///
    /// The arguments are evaluated in source order before anything else is
    /// done (docs/SEMANTICS.md); they bind by name to declared functions and
    /// methods, and function values alike.
    fn call(
        &mut self,
        index: (usize, usize),
        name: &str,
        receiver: Option<Value>,
        args: &[KeywordArg],
        span: Span,
        frame: &Rc<Frame>,
    ) -> EvalResult {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(&arg.value, frame)?);
        }
        if let Some((builtin, params)) = self.symbols.builtin_at(&index) {
            let mut ordered = bind_by_name(params, receiver, args, values)
                .map_err(|message| err(message, span))?;
            let receiver = ordered.remove(0);
            return value::execute_builtin(builtin, &receiver, &ordered)
                .map_err(|message| err(message, span));
        }

        let closure = match frame.get(index) {
            Some(Value::Fn(closure)) => closure,
            found => return Err(not_callable(name, found, span)),
        };
        let ordered = if receiver.is_some() || self.symbols.is_function(&index) {
            bind_by_name(&closure.func.params, receiver, args, values)
                .map_err(|message| err(message, span))?
        } else {
            let ty = self.symbols.get_symbol_type(&index).ok_or_else(|| {
                err(
                    format!("internal error: function value '{name}' has no type"),
                    span,
                )
            })?;
            let resolved = crate::semantic::resolve_type(&ty, self.symbols, index.0)
                .map_err(|e| err(e.to_string(), span))?;
            let DataType::Fn { params, .. } = resolved else {
                return Err(not_callable(name, Some(Value::Fn(closure)), span));
            };
            let params: Vec<crate::syntax::Param> = params
                .into_iter()
                .map(|p| crate::syntax::Param {
                    name: p.name,
                    data_type: p.data_type,
                    index: (0, 0),
                    copy: false,
                    span: Span::NONE,
                })
                .collect();
            bind_by_name(&params, None, args, values).map_err(|message| err(message, span))?
        };
        self.invoke(&closure, ordered, span)
    }

    /// Run `closure` with `values` bound to its parameters in order. The
    /// call gets a fresh frame chained to the closure's environment.
    ///
    /// A `cpy` parameter is simply a mutable binding of the argument value;
    /// nothing is deep-copied, so a struct passed to a `cpy` parameter is
    /// still shared with the caller (structs have reference semantics).
    fn invoke(&mut self, closure: &Rc<Closure>, values: Vec<Value>, span: Span) -> EvalResult {
        if self.depth >= CALL_DEPTH_LIMIT {
            return Err(depth_exceeded(span));
        }
        let frame = self.new_frame(closure.scope, &closure.env);
        for (param, value) in closure.func.params.iter().zip(values) {
            frame.set_slot(param.index.1, value);
        }
        self.depth += 1;
        let result = self.eval_branch(&closure.func.body, &frame);
        self.depth -= 1;
        result
    }
}

// The error constructors below are kept out of the evaluation functions so
// that their formatting temporaries do not widen the frames on the recursion
// path.

#[cold]
fn depth_exceeded(span: Span) -> Box<RuntimeError> {
    err(
        format!("call depth limit of {CALL_DEPTH_LIMIT} exceeded"),
        span,
    )
}

#[cold]
fn not_callable(name: &str, found: Option<Value>, span: Span) -> Box<RuntimeError> {
    match found {
        Some(other) => err(
            format!(
                "internal error: '{name}' is not a function but a {}",
                other.kind()
            ),
            span,
        ),
        None => err(
            format!("internal error: function '{name}' has no value"),
            span,
        ),
    }
}

#[cold]
/// Write to stdout under its lock. A closed pipe (`lift prog.lt | head`) ends
/// the program quietly, as the JIT runtime does; any other write failure is
/// fatal.
pub fn write_stdout(f: impl FnOnce(&mut std::io::StdoutLock<'static>) -> std::io::Result<()>) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if let Err(e) = f(&mut out).and_then(|()| out.flush()) {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        eprintln!("could not write to stdout: {e}");
        std::process::exit(1);
    }
}

/// The value of the variable at `index`.
fn load(frame: &Rc<Frame>, name: &str, index: (usize, usize), span: Span) -> EvalResult {
    match frame.get(index) {
        Some(value) => Ok(value),
        None => Err(unbound(name, span)),
    }
}

#[cold]
fn unbound(name: &str, span: Span) -> Box<RuntimeError> {
    err(
        format!("internal error: variable '{name}' has no value"),
        span,
    )
}

/// Arrange keyword arguments in the order of `params`. `receiver`, when
/// given, is the value of the parameter named `self`. The analyser has
/// already rejected unknown, duplicate and missing names, so a failure here
/// is an internal error.
fn bind_by_name(
    params: &[Param],
    receiver: Option<Value>,
    args: &[KeywordArg],
    values: Vec<Value>,
) -> Result<Vec<Value>, String> {
    let mut bound: Vec<Option<Value>> = vec![None; params.len()];
    if let Some(receiver) = receiver {
        let position = params
            .iter()
            .position(|p| p.name == "self")
            .ok_or_else(|| "internal error: method has no `self` parameter".to_string())?;
        bound[position] = Some(receiver);
    }
    for (arg, value) in args.iter().zip(values) {
        let position = params
            .iter()
            .position(|p| p.name == arg.name)
            .ok_or_else(|| format!("internal error: no parameter named '{}'", arg.name))?;
        bound[position] = Some(value);
    }
    bound
        .into_iter()
        .zip(params)
        .map(|(value, param)| {
            value.ok_or_else(|| format!("internal error: missing argument '{}'", param.name))
        })
        .collect()
}
