//! A thread-safe index of the definitions and references in one document,
//! built from the prepared AST so hover, go-to-definition and document
//! symbols can be answered without touching the compiler again.
//!
//! The `SymbolTable` cannot be kept by the server: it holds `Rc<str>` and so
//! is neither `Send` nor `Sync`. This index is plain owned data — names, byte
//! spans and types rendered to text — and crosses threads freely. Because
//! `Expr::prepare` writes the `(scope, slot)` each `Variable`, `Call` and
//! `Assign` resolved to back into the AST, a reference maps to its definition
//! through that index alone; no table lookup happens at request time.
//!
//! Type names are not slot-resolved by the front end (`DefineType` never gets
//! an index), so references to types are recorded by name instead. `DataType`
//! carries no span either; the identifiers naming a type inside an annotation
//! are located by searching the text of the enclosing node.

use std::collections::HashMap;

use crate::syntax::{DataType, Expr, Function, Param, Span};

/// What a [`Definition`] introduces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefKind {
    /// A `let` / `let var` binding.
    Variable,
    /// A function parameter, including a method's implicit `self`.
    Parameter,
    /// A `function name(...)`.
    Function,
    /// A `function Type.name(...)`; `name` is the dotted `Type.name`.
    Method,
    /// A `type` definition, alias or struct.
    Type,
}

#[derive(Clone, Debug)]
pub struct Definition {
    pub name: String,
    pub kind: DefKind,
    /// The type in Lift syntax (`Int`, `List of Str`, `Fn(value: Int): Str`).
    /// For functions and methods this is the signature without the name,
    /// `(a: Int, cpy b: Str): Bool`; for a struct type, `struct(name: Str)`.
    pub type_text: String,
    /// The identifier being defined. `Span::NONE` for names with no source
    /// text (a method's synthesized `self`).
    pub name_span: Span,
    /// The whole definition, for document-symbol ranges. For a function this
    /// spans from `function` to the closing brace of its body.
    pub span: Span,
    /// `let var` (or a `cpy` parameter).
    pub mutable: bool,
    /// A `cpy` parameter.
    pub copy: bool,
}

impl Definition {
    /// The definition as one line of Lift, the way it would be written:
    /// `let var n: Int`, `cpy x: Int`, `function f(a: Int): Str`,
    /// `type P = struct(name: Str)`.
    pub fn hover_text(&self) -> String {
        match self.kind {
            DefKind::Variable => format!(
                "let {}{}: {}",
                if self.mutable { "var " } else { "" },
                self.name,
                self.type_text
            ),
            DefKind::Parameter => format!(
                "{}{}: {}",
                if self.copy { "cpy " } else { "" },
                self.name,
                self.type_text
            ),
            DefKind::Function | DefKind::Method => {
                format!("function {}{}", self.name, self.type_text)
            }
            DefKind::Type => format!("type {} = {}", self.name, self.type_text),
        }
    }
}

/// One entry of the document-symbol tree: a definition and the definitions
/// nested inside it (the `let`s and functions in a function body).
#[derive(Clone, Debug)]
pub struct SymbolNode {
    /// Index into [`Index::definitions`].
    pub def: usize,
    pub children: Vec<SymbolNode>,
}

#[derive(Clone, Debug)]
enum Target {
    Slot((usize, usize)),
    Type(String),
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    definitions: Vec<Definition>,
    /// `(scope, slot)` written by `prepare` → definition.
    by_slot: HashMap<(usize, usize), usize>,
    /// Type name → definition, for the name-resolved type references.
    types_by_name: HashMap<String, usize>,
    /// Every reference: the identifier's span and what it resolved to.
    references: Vec<(Span, Target)>,
    /// Top-level definitions in source order, with nested ones beneath.
    symbols: Vec<SymbolNode>,
}

impl Index {
    /// Walk a prepared AST. `text` is the source the AST was parsed from; it is
    /// needed to locate identifiers inside nodes whose span covers more than
    /// the name (`let x = …`, `function f`, type annotations).
    pub fn build(ast: &Expr, text: &str) -> Index {
        let mut builder = Builder {
            text,
            index: Index::default(),
            containers: vec![Vec::new()],
        };
        builder.walk(ast);
        let mut index = builder.index;
        index.symbols = builder.containers.pop().unwrap_or_default();
        index
    }

    pub fn definitions(&self) -> &[Definition] {
        &self.definitions
    }

    pub fn definition(&self, id: usize) -> &Definition {
        &self.definitions[id]
    }

    /// The document-symbol tree.
    pub fn symbols(&self) -> &[SymbolNode] {
        &self.symbols
    }

    /// Number of recorded references (for tests).
    pub fn reference_count(&self) -> usize {
        self.references.len()
    }

    /// The definition the identifier at `byte` refers to (or is), with the span
    /// of that identifier. A cursor just past the last character still counts
    /// as on the identifier, which is how editors place it after typing.
    pub fn definition_at(&self, byte: usize) -> Option<(Span, &Definition)> {
        let hit = |s: Span| !s.is_none() && s.start() <= byte && byte <= s.end();
        for (span, target) in &self.references {
            if hit(*span) {
                if let Some(def) = self.resolve(target) {
                    return Some((*span, def));
                }
            }
        }
        self.definitions
            .iter()
            .find(|d| hit(d.name_span))
            .map(|d| (d.name_span, d))
    }

    fn resolve(&self, target: &Target) -> Option<&Definition> {
        let id = match target {
            Target::Slot(slot) => *self.by_slot.get(slot)?,
            Target::Type(name) => *self.types_by_name.get(name)?,
        };
        self.definitions.get(id)
    }
}

/// Render a type the way Lift source spells it.
pub fn render_type(ty: &DataType) -> String {
    match ty {
        DataType::Set { .. } | DataType::IntConstraint(_) | DataType::IntSubset(_) => {
            ty.to_string()
        }
        DataType::Unsolved => "?".to_string(),
        DataType::Unit => "Unit".to_string(),
        DataType::Range => "Range".to_string(),
        DataType::Str => "Str".to_string(),
        DataType::Int => "Int".to_string(),
        DataType::Flt => "Flt".to_string(),
        DataType::Bool => "Bool".to_string(),
        DataType::Map {
            key_type,
            value_type,
        } => format!(
            "Map of {} to {}",
            render_type(key_type),
            render_type(value_type)
        ),
        DataType::List { element_type } => format!("List of {}", render_type(element_type)),
        DataType::Struct(def) => format!("struct({})", render_params(&def.fields)),
        DataType::Enum(def) => {
            let variants: Vec<String> = def
                .variants
                .iter()
                .map(|v| format!("{}({})", v.name, render_params(&v.fields)))
                .collect();
            format!("enum({})", variants.join(", "))
        }
        DataType::TypeRef(name) => name.clone(),
        DataType::Fn {
            params,
            return_type,
        } => {
            let params: Vec<String> = params
                .iter()
                .map(|p| format!("{}: {}", p.name, render_type(&p.data_type)))
                .collect();
            format!("Fn({}): {}", params.join(", "), render_type(return_type))
        }
    }
}

fn render_params(params: &[Param]) -> String {
    let rendered: Vec<String> = params
        .iter()
        .map(|p| {
            format!(
                "{}{}: {}",
                if p.copy { "cpy " } else { "" },
                p.name,
                render_type(&p.data_type)
            )
        })
        .collect();
    rendered.join(", ")
}

/// A function's signature without its name: `(a: Int): Str`. The `self` that
/// `prepare` injects into methods has no source span and is left out.
fn signature(func: &Function) -> String {
    let params: Vec<Param> = func
        .params
        .iter()
        .filter(|p| !(p.name == "self" && p.span.is_none()))
        .cloned()
        .collect();
    format!(
        "({}): {}",
        render_params(&params),
        render_type(&func.return_type)
    )
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The first whole-word occurrence of `word` inside `range` of `text`.
fn find_word(text: &str, range: Span, word: &str) -> Option<Span> {
    find_words(text, range, word).into_iter().next()
}

/// Every whole-word occurrence of `word` inside `range` of `text`.
fn find_words(text: &str, range: Span, word: &str) -> Vec<Span> {
    let mut found = Vec::new();
    if word.is_empty() {
        return found;
    }
    let Some(hay) = text.get(range.start()..range.end()) else {
        return found;
    };
    let mut from = 0;
    while let Some(pos) = hay[from..].find(word) {
        let abs = from + pos;
        let end = abs + word.len();
        let before_ok = !hay[..abs].chars().next_back().is_some_and(is_ident_char);
        let after_ok = !hay[end..].chars().next().is_some_and(is_ident_char);
        if before_ok && after_ok {
            found.push(Span(range.start() + abs, range.start() + end));
        }
        from = end;
    }
    found
}

/// Collect the user-defined type names a type mentions, e.g. `Age` and
/// `Person` in `Map of Age to Person`.
fn type_names(ty: &DataType, out: &mut Vec<String>) {
    match ty {
        DataType::Set { element_type } => type_names(element_type, out),
        DataType::IntConstraint(_) | DataType::IntSubset(_) => {}
        DataType::TypeRef(name) => out.push(name.clone()),
        DataType::List { element_type } => type_names(element_type, out),
        DataType::Map {
            key_type,
            value_type,
        } => {
            type_names(key_type, out);
            type_names(value_type, out);
        }
        DataType::Struct(def) => {
            for field in &def.fields {
                type_names(&field.data_type, out);
            }
        }
        DataType::Enum(def) => {
            for variant in &def.variants {
                for field in &variant.fields {
                    type_names(&field.data_type, out);
                }
            }
        }
        DataType::Fn {
            params,
            return_type,
        } => {
            for p in params {
                type_names(&p.data_type, out);
            }
            type_names(return_type, out);
        }
        DataType::Unsolved
        | DataType::Unit
        | DataType::Range
        | DataType::Str
        | DataType::Int
        | DataType::Flt
        | DataType::Bool => {}
    }
}

/// The `(0, 0)` slot is where every node starts before `prepare` resolves it,
/// and the built-ins seeded by `SymbolTable::add_builtins` occupy the first
/// slots of scope 0, so no user definition ever lives there. Treat it as
/// "unresolved" — a failed analysis leaves it behind — rather than mapping
/// every unresolved name to whatever sits in that slot.
fn is_resolved(slot: (usize, usize)) -> bool {
    slot != (0, 0)
}

struct Builder<'a> {
    text: &'a str,
    index: Index,
    /// One symbol list per open function body; the last is the innermost.
    containers: Vec<Vec<SymbolNode>>,
}

impl Builder<'_> {
    fn add_definition(&mut self, def: Definition) -> usize {
        self.index.definitions.push(def);
        self.index.definitions.len() - 1
    }

    fn register_slot(&mut self, slot: (usize, usize), def: usize) {
        if is_resolved(slot) {
            self.index.by_slot.entry(slot).or_insert(def);
        }
    }

    fn add_symbol(&mut self, def: usize, children: Vec<SymbolNode>) {
        if let Some(container) = self.containers.last_mut() {
            container.push(SymbolNode { def, children });
        }
    }

    fn reference(&mut self, span: Span, slot: (usize, usize)) {
        if is_resolved(slot) && !span.is_none() {
            self.index.references.push((span, Target::Slot(slot)));
        }
    }

    /// A type name at a known position (the head of a struct literal).
    fn type_reference_at(&mut self, start: usize, name: &str) {
        let end = start + name.len();
        if self.text.get(start..end) == Some(name) {
            self.index
                .references
                .push((Span(start, end), Target::Type(name.to_string())));
        }
    }

    /// Every user type name `ty` mentions, wherever it appears as a word inside
    /// `range` — the text of an annotation.
    fn type_references_in(&mut self, range: Span, ty: &DataType) {
        if range.end() <= range.start() {
            return;
        }
        let mut names = Vec::new();
        type_names(ty, &mut names);
        names.sort();
        names.dedup();
        for name in names {
            for span in find_words(self.text, range, &name) {
                self.index
                    .references
                    .push((span, Target::Type(name.clone())));
            }
        }
    }

    fn walk(&mut self, expr: &Expr) {
        match expr {
            Expr::Program { body, .. } | Expr::Block { body, .. } => {
                for e in body {
                    self.walk(e);
                }
            }
            Expr::Output { data, .. } | Expr::ListLiteral { data, .. } => {
                for e in data {
                    self.walk(e);
                }
            }
            Expr::MapLiteral { data, .. } => {
                for (_, v) in data {
                    self.walk(v);
                }
            }
            Expr::StructLiteral {
                type_name,
                fields,
                span,
            } => {
                self.type_reference_at(span.start(), type_name);
                for (_, v) in fields {
                    self.walk(v);
                }
            }
            Expr::EnumLiteral {
                type_name,
                fields,
                span,
                ..
            } => {
                self.type_reference_at(span.start(), type_name);
                for (_, value) in fields {
                    self.walk(value);
                }
            }
            Expr::Match { value, arms, .. } => {
                self.walk(value);
                for arm in arms {
                    for (name, index) in arm.bindings.iter().zip(&arm.indexes) {
                        let name_span = find_word(self.text, arm.span, name).unwrap_or(Span::NONE);
                        let def = self.add_definition(Definition {
                            name: name.clone(),
                            kind: DefKind::Variable,
                            type_text: "?".to_string(),
                            name_span,
                            span: arm.span,
                            mutable: false,
                            copy: false,
                        });
                        self.register_slot(*index, def);
                        self.add_symbol(def, Vec::new());
                    }
                    self.walk(&arm.body);
                }
            }
            Expr::FieldAccess { expr, .. }
            | Expr::UnaryExpr { expr, .. }
            | Expr::Len { expr, .. } => self.walk(expr),
            Expr::FieldAssign { expr, value, .. } => {
                self.walk(expr);
                self.walk(value);
            }
            Expr::BinaryExpr { left, right, .. } => {
                self.walk(left);
                self.walk(right);
            }
            Expr::Assign {
                name,
                value,
                index,
                span,
            } => {
                let end = span.start() + name.len();
                if self.text.get(span.start()..end) == Some(name.as_str()) {
                    self.reference(Span(span.start(), end), *index);
                }
                self.walk(value);
            }
            Expr::Variable { index, span, .. } => self.reference(*span, *index),
            Expr::Call {
                fn_name,
                index,
                args,
                span,
            } => {
                let end = span.start() + fn_name.len();
                if self.text.get(span.start()..end) == Some(fn_name.as_str()) {
                    self.reference(Span(span.start(), end), *index);
                }
                for arg in args {
                    self.walk(&arg.value);
                }
            }
            Expr::MethodCall {
                receiver,
                method_name,
                fn_index,
                args,
                span,
            } => {
                self.walk(receiver);
                if let Some(name_span) = self.method_name_span(receiver.span(), method_name, *span)
                {
                    self.reference(name_span, *fn_index);
                }
                for arg in args {
                    self.walk(&arg.value);
                }
            }
            Expr::DefineFunction {
                fn_name,
                index,
                value,
                span,
            } => self.define_function(fn_name, *index, value, *span),
            Expr::Lambda { value, span, .. } => self.walk_function(value, *span),
            Expr::Let {
                var_name,
                index,
                data_type,
                value,
                mutable,
                span,
            } => {
                if var_name.starts_with('@') {
                    self.walk(value);
                    return;
                }
                let name_span = find_word(self.text, *span, var_name).unwrap_or(Span::NONE);
                let def = self.add_definition(Definition {
                    name: var_name.clone(),
                    kind: DefKind::Variable,
                    type_text: render_type(data_type),
                    name_span,
                    span: *span,
                    mutable: *mutable,
                    copy: false,
                });
                self.register_slot(*index, def);
                self.add_symbol(def, Vec::new());
                // A type annotation sits between the name and the value.
                let value_span = value.span();
                let annotation_end = if value_span.is_none() {
                    span.end()
                } else {
                    value_span.start()
                };
                if !name_span.is_none() {
                    self.type_references_in(Span(name_span.end(), annotation_end), data_type);
                }
                self.walk(value);
            }
            Expr::DefineType {
                type_name,
                definition,
                span,
                ..
            } => {
                let name_span = find_word(self.text, *span, type_name).unwrap_or(Span::NONE);
                let def = self.add_definition(Definition {
                    name: type_name.clone(),
                    kind: DefKind::Type,
                    type_text: render_type(definition),
                    name_span,
                    span: *span,
                    mutable: false,
                    copy: false,
                });
                self.index
                    .types_by_name
                    .entry(type_name.clone())
                    .or_insert(def);
                self.add_symbol(def, Vec::new());
                if !name_span.is_none() {
                    self.type_references_in(Span(name_span.end(), span.end()), definition);
                }
            }
            Expr::If {
                cond,
                then,
                final_else,
                ..
            } => {
                self.walk(cond);
                self.walk(then);
                self.walk(final_else);
            }
            Expr::While { cond, body, .. } => {
                self.walk(cond);
                self.walk(body);
            }
            Expr::For {
                name,
                source,
                body,
                index,
                element_type,
                span,
            } => {
                self.walk(source);
                let name_span = find_word(self.text, *span, name).unwrap_or(Span::NONE);
                let def = self.add_definition(Definition {
                    name: name.clone(),
                    kind: DefKind::Variable,
                    type_text: render_type(element_type),
                    name_span,
                    span: *span,
                    mutable: false,
                    copy: false,
                });
                self.register_slot(*index, def);
                self.add_symbol(def, Vec::new());
                self.walk(body);
            }
            Expr::Index {
                expr, index: idx, ..
            } => {
                self.walk(expr);
                self.walk(idx);
            }
            // Literals, ranges, `Unit` and the interpreter's runtime values
            // neither define nor refer to anything.
            _ => {}
        }
    }

    fn define_function(&mut self, fn_name: &str, slot: (usize, usize), value: &Expr, header: Span) {
        let Expr::Lambda {
            value: func,
            span: lambda_span,
            ..
        } = value
        else {
            self.walk(value);
            return;
        };
        let kind = if fn_name.contains('.') {
            DefKind::Method
        } else {
            DefKind::Function
        };
        let name_span = self.function_name_span(header, fn_name);
        let full = Span(header.start(), lambda_span.end().max(header.end()));
        let def = self.add_definition(Definition {
            name: fn_name.to_string(),
            kind,
            type_text: signature(func),
            name_span,
            span: full,
            mutable: false,
            copy: false,
        });
        self.register_slot(slot, def);
        self.containers.push(Vec::new());
        self.walk_function(func, *lambda_span);
        let children = self.containers.pop().unwrap_or_default();
        self.add_symbol(def, children);
    }

    /// The name inside a `function name` / `function Type.name` header: what
    /// follows the keyword, up to the header's end.
    fn function_name_span(&self, header: Span, fn_name: &str) -> Span {
        const KEYWORD: &str = "function";
        if let Some(text) = self.text.get(header.start()..header.end()) {
            if let Some(rest) = text.strip_prefix(KEYWORD) {
                let lead = rest.len() - rest.trim_start().len();
                let start = header.start() + KEYWORD.len() + lead;
                if start < header.end() {
                    return Span(start, header.end());
                }
            }
        }
        // Fall back to the last `fn_name.len()` bytes of the header.
        Span(header.end().saturating_sub(fn_name.len()), header.end())
    }

    /// Parameters, return-type annotation and body of a function or lambda.
    fn walk_function(&mut self, func: &Function, lambda_span: Span) {
        let mut params_end = lambda_span.start();
        for p in &func.params {
            self.define_param(p);
            if !p.span.is_none() {
                params_end = params_end.max(p.span.end());
            }
        }
        // The return type is written between the parameter list and the body.
        let body_span = func.body.span();
        if !body_span.is_none() && body_span.start() > params_end {
            self.type_references_in(Span(params_end, body_span.start()), &func.return_type);
        }
        self.walk(&func.body);
    }

    fn define_param(&mut self, p: &Param) {
        let name_span = if p.span.is_none() {
            Span::NONE
        } else {
            find_word(self.text, p.span, &p.name).unwrap_or(Span::NONE)
        };
        let def = self.add_definition(Definition {
            name: p.name.clone(),
            kind: DefKind::Parameter,
            type_text: render_type(&p.data_type),
            name_span,
            span: p.span,
            mutable: p.copy,
            copy: p.copy,
        });
        self.register_slot(p.index, def);
        if !name_span.is_none() {
            self.type_references_in(Span(name_span.end(), p.span.end()), &p.data_type);
        }
    }

    /// The method name in `receiver.name(...)`: the identifier after the first
    /// `.` past the receiver.
    fn method_name_span(&self, receiver: Span, method_name: &str, call: Span) -> Option<Span> {
        let rest = self.text.get(receiver.end()..call.end())?;
        let dot = rest.find('.')?;
        let after = &rest[dot + 1..];
        let lead = after.len() - after.trim_start().len();
        let start = receiver.end() + dot + 1 + lead;
        let end = start + method_name.len();
        (self.text.get(start..end) == Some(method_name)).then_some(Span(start, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symboltable::SymbolTable;

    fn index_of(src: &str) -> Index {
        let mut ast = crate::grammar::ProgramParser::new()
            .parse(src)
            .expect("test program should parse");
        let mut symbols = SymbolTable::new();
        let _ = ast.prepare(&mut symbols);
        Index::build(&ast, src)
    }

    /// Byte offset of the `n`th (0-based) occurrence of `needle` in `src`.
    fn at(src: &str, needle: &str, n: usize) -> usize {
        src.match_indices(needle)
            .nth(n)
            .map(|(i, _)| i)
            .unwrap_or_else(|| panic!("occurrence {n} of {needle:?} not found"))
    }

    fn covered(src: &str, span: Span) -> &str {
        &src[span.start()..span.end()]
    }

    const PROGRAM: &str = "let s = 'hi';\n\
function greet(who: Str): Str {\n    let t = who + s;\n    t\n};\n\
let r = greet(who: s);\n\
output(r)";

    #[test]
    fn variable_reference_resolves_to_its_let() {
        let index = index_of(PROGRAM);
        // The `s` passed as an argument, on the `let r` line.
        let (span, def) = index
            .definition_at(at(PROGRAM, "who: s", 0) + 5)
            .expect("reference should resolve");
        assert_eq!(covered(PROGRAM, span), "s");
        assert_eq!(def.kind, DefKind::Variable);
        assert_eq!(def.hover_text(), "let s: Str");
        assert_eq!(covered(PROGRAM, def.name_span), "s");
        assert_eq!(covered(PROGRAM, def.span), "let s = 'hi'");
    }

    #[test]
    fn call_resolves_to_the_function_with_its_signature() {
        let index = index_of(PROGRAM);
        let (span, def) = index
            .definition_at(at(PROGRAM, "greet(who: s)", 0) + 2)
            .expect("call should resolve");
        assert_eq!(covered(PROGRAM, span), "greet");
        assert_eq!(def.kind, DefKind::Function);
        assert_eq!(def.hover_text(), "function greet(who: Str): Str");
        assert_eq!(covered(PROGRAM, def.name_span), "greet");
        assert!(covered(PROGRAM, def.span).starts_with("function greet"));
        assert!(covered(PROGRAM, def.span).ends_with('}'));
    }

    #[test]
    fn parameter_reference_resolves_inside_the_body() {
        let index = index_of(PROGRAM);
        let (_, def) = index
            .definition_at(at(PROGRAM, "who + s", 0))
            .expect("parameter should resolve");
        assert_eq!(def.kind, DefKind::Parameter);
        assert_eq!(def.hover_text(), "who: Str");
        assert_eq!(covered(PROGRAM, def.name_span), "who");
    }

    #[test]
    fn cursor_on_a_definition_name_finds_it() {
        let index = index_of(PROGRAM);
        let (_, def) = index
            .definition_at(at(PROGRAM, "let t", 0) + 4)
            .expect("definition name should hit");
        assert_eq!(def.name, "t");
        assert_eq!(def.hover_text(), "let t: Str");
    }

    #[test]
    fn cursor_just_past_an_identifier_still_hits() {
        let index = index_of(PROGRAM);
        let end = at(PROGRAM, "greet(who: s)", 0) + "greet".len();
        let (_, def) = index
            .definition_at(end)
            .expect("end of identifier should hit");
        assert_eq!(def.name, "greet");
    }

    #[test]
    fn document_symbols_nest_lets_under_their_function() {
        let index = index_of(PROGRAM);
        let names: Vec<(&str, Vec<&str>)> = index
            .symbols()
            .iter()
            .map(|n| {
                (
                    index.definition(n.def).name.as_str(),
                    n.children
                        .iter()
                        .map(|c| index.definition(c.def).name.as_str())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            names,
            vec![("s", vec![]), ("greet", vec!["t"]), ("r", vec![])]
        );
    }

    const TYPES: &str = "type Age = Int;\n\
type Person = struct(name: Str, age: Age);\n\
let p = Person(name: 'a', age: 1);\n\
function show(q: Person): Str { q.name };\n\
let ages: List of Age = [1];\n\
output(show(q: p))";

    #[test]
    fn struct_literal_and_annotations_resolve_to_the_type() {
        let index = index_of(TYPES);
        let (_, def) = index
            .definition_at(at(TYPES, "Person(name", 0))
            .expect("struct literal head should resolve");
        assert_eq!(def.kind, DefKind::Type);
        assert_eq!(
            def.hover_text(),
            "type Person = struct(name: Str, age: Age)"
        );
        assert_eq!(covered(TYPES, def.name_span), "Person");

        let (_, def) = index
            .definition_at(at(TYPES, "q: Person", 0) + 3)
            .expect("parameter annotation should resolve");
        assert_eq!(def.name, "Person");

        let (_, def) = index
            .definition_at(at(TYPES, "List of Age", 0) + 8)
            .expect("let annotation should resolve");
        assert_eq!(def.hover_text(), "type Age = Int");

        // The `Age` inside the struct definition refers to the alias too.
        let (_, def) = index
            .definition_at(at(TYPES, "age: Age", 0) + 5)
            .expect("field annotation should resolve");
        assert_eq!(def.name, "Age");
    }

    #[test]
    fn method_call_resolves_to_the_user_method() {
        let src = "function Str.exclaim(): Str { self + '!' };\nlet s = 'hi';\noutput(s.exclaim())";
        let index = index_of(src);
        let (span, def) = index
            .definition_at(at(src, "s.exclaim", 0) + 3)
            .expect("method call should resolve");
        assert_eq!(covered(src, span), "exclaim");
        assert_eq!(def.kind, DefKind::Method);
        assert_eq!(def.hover_text(), "function Str.exclaim(): Str");
        assert_eq!(covered(src, def.name_span), "Str.exclaim");
        // `self` is known but has no source location.
        let this = index
            .definitions()
            .iter()
            .find(|d| d.name == "self")
            .expect("self should be indexed");
        assert!(this.name_span.is_none());
        assert_eq!(this.hover_text(), "self: Str");
    }

    #[test]
    fn assignment_target_resolves_to_a_mutable_let() {
        let src = "let var n = 1;\nn := n + 1;\noutput(n)";
        let index = index_of(src);
        let (span, def) = index
            .definition_at(at(src, "n :=", 0))
            .expect("assignment target should resolve");
        assert_eq!(covered(src, span), "n");
        assert_eq!(def.hover_text(), "let var n: Int");
    }

    #[test]
    fn cpy_parameter_renders_with_its_modifier() {
        let src = "function inc(cpy x: Int): Int { x := x + 1; x };\noutput(inc(x: 1))";
        let index = index_of(src);
        let (_, def) = index
            .definition_at(at(src, "x := x", 0))
            .expect("cpy parameter should resolve");
        assert_eq!(def.hover_text(), "cpy x: Int");
        let (_, func) = index
            .definition_at(at(src, "inc(x: 1)", 0))
            .expect("call should resolve");
        assert_eq!(func.hover_text(), "function inc(cpy x: Int): Int");
    }

    #[test]
    fn unresolved_names_do_not_map_to_slot_zero() {
        // `bogus` is a name error: prepare stops, leaving its index at (0, 0).
        let src = "let x = 1;\nlet y = bogus + 1;\noutput(x)";
        let index = index_of(src);
        assert!(index.definition_at(at(src, "bogus", 0)).is_none());
    }

    #[test]
    fn nothing_at_a_literal() {
        let index = index_of(PROGRAM);
        assert!(index.definition_at(at(PROGRAM, "'hi'", 0) + 1).is_none());
    }

    #[test]
    fn renders_every_type() {
        use crate::syntax::StructDef;
        assert_eq!(
            render_type(&DataType::List {
                element_type: Box::new(DataType::Map {
                    key_type: Box::new(DataType::Str),
                    value_type: Box::new(DataType::TypeRef("Age".into())),
                }),
            }),
            "List of Map of Str to Age"
        );
        assert_eq!(
            render_type(&DataType::Fn {
                params: vec![
                    crate::syntax::FnTypeParam {
                        name: "left".into(),
                        data_type: DataType::Int,
                        span: crate::syntax::Span::NONE,
                    },
                    crate::syntax::FnTypeParam {
                        name: "right".into(),
                        data_type: DataType::Flt,
                        span: crate::syntax::Span::NONE,
                    },
                ],
                return_type: Box::new(DataType::Bool),
            }),
            "Fn(left: Int, right: Flt): Bool"
        );
        assert_eq!(
            render_type(&DataType::Struct(Box::new(StructDef {
                name: "P".into(),
                fields: vec![Param {
                    name: "n".into(),
                    data_type: DataType::Range,
                    index: (0, 0),
                    copy: false,
                    span: Span::NONE,
                }],
            }))),
            "struct(n: Range)"
        );
        assert_eq!(render_type(&DataType::Unsolved), "?");
        assert_eq!(render_type(&DataType::Unit), "Unit");
    }
}
