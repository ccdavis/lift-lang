//! The symbol table: scopes, the symbols and type definitions declared in
//! them, and the checked type of every symbol.
//!
//! A symbol index is `(scope id, slot)`. Scope 0 is the program scope and
//! holds the built-in methods (seeded by [`SymbolTable::add_builtins`]) under
//! their dotted `Type.method` names. Every other scope records its parent, and
//! name lookup walks that chain.
//!
//! Each symbol carries two things in parallel vectors: its compile-time
//! value (`data`: the `Let` that declared a variable, the `Lambda` of a
//! function) and its checked type (`symbol_types`, written by the semantic
//! analyser). Runtime values live in the interpreter's frames, indexed by
//! the same `(scope, slot)`; see [`SymbolTable::slot_count`].

use crate::semantic::CompileError;
use crate::syntax::BuiltinMethod;
use crate::syntax::DataType;
use crate::syntax::Expr;
use crate::syntax::{Function, Param, Span};
use std::collections::HashMap;

/// Placeholder for a list's element type in a built-in method signature
/// (`List.first(): T`). The analyser substitutes the receiver's element type
/// for it when it checks a call.
pub const ELEMENT_PLACEHOLDER: &str = "T";
/// Placeholder for a map's key type in a built-in method signature.
pub const KEY_PLACEHOLDER: &str = "K";
/// Placeholder for a map's value type in a built-in method signature.
pub const VALUE_PLACEHOLDER: &str = "V";

fn placeholder(name: &str) -> DataType {
    DataType::TypeRef(name.to_string())
}

fn list_of(element: DataType) -> DataType {
    DataType::List {
        element_type: Box::new(element),
    }
}

/// The `Fn(...)` type of a function from its signature. Parameter and return
/// types are kept exactly as declared (aliases are not resolved), so a method
/// declared to return an alias keeps returning the alias.
pub fn function_type(func: &Function) -> DataType {
    DataType::Fn {
        params: func
            .params
            .iter()
            .map(|p| crate::syntax::FnTypeParam {
                name: p.name.clone(),
                data_type: p.data_type.clone(),
                span: p.span,
            })
            .collect(),
        return_type: Box::new(func.return_type.clone()),
    }
}

#[derive(Clone, Debug)]
pub struct Scope {
    pub parent: Option<usize>,
    pub data: Vec<Expr>,
    pub types: Vec<DataType>,
    pub name: HashMap<usize, String>,
    pub index: HashMap<String, usize>,
    pub type_name: HashMap<usize, String>,
    pub type_index: HashMap<String, usize>,
    /// The checked type of each symbol, parallel to `data`. Starts as the
    /// declared type (or `Unsolved`) and is finalised by the analyser.
    pub symbol_types: Vec<DataType>,
    /// Source span of each type definition, parallel to `types`.
    pub type_spans: Vec<Span>,
}

impl Scope {
    pub fn print_debug(&self) {
        for kv in &self.index {
            println!("{} : {}", kv.0, kv.1);
        }
    }
}

/// A snapshot of the table's shape, taken with [`SymbolTable::checkpoint`] so
/// that [`SymbolTable::rollback`] can undo everything added afterwards.
#[derive(Clone, Debug)]
pub struct Checkpoint {
    scopes: usize,
    symbols: Vec<usize>,
    types: Vec<usize>,
}

pub struct SymbolTable(Vec<Scope>);

impl Default for SymbolTable {
    fn default() -> Self {
        Self::new()
    }
}

impl SymbolTable {
    pub fn new() -> Self {
        let mut symbols = SymbolTable(Vec::new());
        symbols.create_scope(None);
        symbols
    }

    /// Add the built-in methods to scope 0, once.
    ///
    /// Each is registered with its parameters and return type so calls are
    /// checked like calls to user methods. Receiver-dependent types use the
    /// placeholders [`ELEMENT_PLACEHOLDER`], [`KEY_PLACEHOLDER`] and
    /// [`VALUE_PLACEHOLDER`], which the analyser replaces with the receiver's
    /// element, key and value types.
    pub fn add_builtins(&mut self) -> Result<(), CompileError> {
        if self.find_index_reachable_from("Str.upper", 0).is_some() {
            return Ok(());
        }

        let t = placeholder(ELEMENT_PLACEHOLDER);
        let k = placeholder(KEY_PLACEHOLDER);
        let v = placeholder(VALUE_PLACEHOLDER);
        let list_t = list_of(t.clone());
        let map_kv = DataType::Map {
            key_type: Box::new(k.clone()),
            value_type: Box::new(v.clone()),
        };

        // === String methods ===
        self.add_builtin_method("Str", "upper", DataType::Str, vec![], DataType::Str)?;
        self.add_builtin_method("Str", "lower", DataType::Str, vec![], DataType::Str)?;
        self.add_builtin_method(
            "Str",
            "substring",
            DataType::Str,
            vec![("start", DataType::Int), ("end", DataType::Int)],
            DataType::Str,
        )?;
        self.add_builtin_method(
            "Str",
            "contains",
            DataType::Str,
            vec![("substring", DataType::Str)],
            DataType::Bool,
        )?;
        self.add_builtin_method("Str", "trim", DataType::Str, vec![], DataType::Str)?;
        self.add_builtin_method(
            "Str",
            "split",
            DataType::Str,
            vec![("delimiter", DataType::Str)],
            list_of(DataType::Str),
        )?;
        self.add_builtin_method(
            "Str",
            "replace",
            DataType::Str,
            vec![("old", DataType::Str), ("new", DataType::Str)],
            DataType::Str,
        )?;
        self.add_builtin_method(
            "Str",
            "starts_with",
            DataType::Str,
            vec![("prefix", DataType::Str)],
            DataType::Bool,
        )?;
        self.add_builtin_method(
            "Str",
            "ends_with",
            DataType::Str,
            vec![("suffix", DataType::Str)],
            DataType::Bool,
        )?;
        self.add_builtin_method("Str", "is_empty", DataType::Str, vec![], DataType::Bool)?;

        // === List methods (receiver `List of T`) ===
        self.add_builtin_method("List", "first", list_t.clone(), vec![], t.clone())?;
        self.add_builtin_method("List", "last", list_t.clone(), vec![], t.clone())?;
        self.add_builtin_method(
            "List",
            "contains",
            list_t.clone(),
            vec![("item", t.clone())],
            DataType::Bool,
        )?;
        self.add_builtin_method(
            "List",
            "slice",
            list_t.clone(),
            vec![("start", DataType::Int), ("end", DataType::Int)],
            list_t.clone(),
        )?;
        self.add_builtin_method("List", "reverse", list_t.clone(), vec![], list_t.clone())?;
        // `join` is only defined on `List of Str`; the analyser checks the
        // receiver's element type separately.
        self.add_builtin_method(
            "List",
            "join",
            list_of(DataType::Str),
            vec![("separator", DataType::Str)],
            DataType::Str,
        )?;
        self.add_builtin_method(
            "List",
            "append",
            list_t.clone(),
            vec![("item", t.clone())],
            list_t.clone(),
        )?;
        self.add_builtin_method(
            "List",
            "concat",
            list_t.clone(),
            vec![("other", list_t.clone())],
            list_t.clone(),
        )?;
        self.add_builtin_method(
            "List",
            "updated",
            list_t.clone(),
            vec![("index", DataType::Int), ("item", t)],
            list_t.clone(),
        )?;
        self.add_builtin_method("List", "is_empty", list_t, vec![], DataType::Bool)?;

        // === Map methods (receiver `Map of K to V`) ===
        self.add_builtin_method("Map", "keys", map_kv.clone(), vec![], list_of(k.clone()))?;
        self.add_builtin_method(
            "Map",
            "with",
            map_kv.clone(),
            vec![("key", k.clone()), ("value", v.clone())],
            map_kv.clone(),
        )?;
        self.add_builtin_method(
            "Map",
            "without",
            map_kv.clone(),
            vec![("key", k.clone())],
            map_kv.clone(),
        )?;
        self.add_builtin_method("Map", "values", map_kv.clone(), vec![], list_of(v))?;
        self.add_builtin_method(
            "Map",
            "contains_key",
            map_kv.clone(),
            vec![("key", k)],
            DataType::Bool,
        )?;
        self.add_builtin_method("Map", "is_empty", map_kv, vec![], DataType::Bool)?;

        Ok(())
    }

    fn add_builtin_method(
        &mut self,
        type_name: &str,
        method_name: &str,
        receiver_type: DataType,
        additional_params: Vec<(&str, DataType)>,
        return_type: DataType,
    ) -> Result<(), CompileError> {
        let full_name = format!("{}.{}", type_name, method_name);

        let mut all_params = vec![Param {
            name: "self".to_string(),
            data_type: receiver_type,
            index: (0, 0),
            copy: false,
            span: Span::NONE,
        }];
        for (param_name, param_type) in additional_params {
            all_params.push(Param {
                name: param_name.to_string(),
                data_type: param_type,
                index: (0, 0),
                copy: false,
                span: Span::NONE,
            });
        }

        let builtin = BuiltinMethod::from_name(type_name, method_name);
        debug_assert!(
            builtin.is_some(),
            "{full_name} is not in BuiltinMethod::ALL"
        );
        let func = Function {
            params: all_params,
            return_type,
            body: Box::new(Expr::Unit), // The backends implement the body.
            receiver_type: Some(type_name.to_string()),
            builtin,
        };

        let def_func = Expr::DefineFunction {
            fn_name: full_name.clone(),
            index: (0, 0),
            value: Box::new(Expr::Lambda {
                value: func,
                environment: 0,
                span: Span::NONE,
            }),
            span: Span::NONE,
        };

        self.add_symbol(&full_name, def_func, 0)?;
        Ok(())
    }

    pub fn print_debug(&self) {
        for (s, scope) in self.0.iter().enumerate() {
            println!("Scope {s} ------- ");
            scope.print_debug();
        }
    }

    pub fn create_scope(&mut self, parent: Option<usize>) -> usize {
        self.0.push(Scope::new(parent));
        self.0.len() - 1
    }

    /// The parent of `scope`, or `None` for the program scope.
    pub fn scope_parent(&self, scope: usize) -> Option<usize> {
        self.0.get(scope).and_then(|s| s.parent)
    }

    /// Whether `scope` is `ancestor` itself or nested (at any depth) inside it.
    pub fn scope_is_within(&self, scope: usize, ancestor: usize) -> bool {
        let mut current = Some(scope);
        while let Some(s) = current {
            if s == ancestor {
                return true;
            }
            current = self.scope_parent(s);
        }
        false
    }

    /// Slot of `symbol_name` in exactly `current_scope_id` (no parent walk).
    pub fn get_index_in_scope(&self, symbol_name: &str, current_scope_id: usize) -> Option<usize> {
        self.0[current_scope_id].get_index(symbol_name)
    }

    /// Find `symbol_name` in `current_scope_id` or the nearest enclosing scope
    /// that declares it.
    pub fn find_index_reachable_from(
        &self,
        symbol_name: &str,
        current_scope_id: usize,
    ) -> Option<(usize, usize)> {
        let mut scope = Some(current_scope_id);
        while let Some(s) = scope {
            if let Some(index) = self.0[s].get_index(symbol_name) {
                return Some((s, index));
            }
            scope = self.0[s].parent;
        }
        None
    }

    /// Register the type definition `name = value` in `scope`.
    pub fn add_type(
        &mut self,
        name: &str,
        value: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<usize, CompileError> {
        self.0[scope].add_type(name, value.clone(), span)
    }

    /// Look `name` up as a type in `scope` or any enclosing scope.
    pub fn lookup_type(&self, name: &str, scope: usize) -> Option<DataType> {
        self.lookup_type_with_scope(name, scope).map(|(_, t)| t)
    }

    /// Like [`SymbolTable::lookup_type`], also returning the scope that
    /// defines the type — the scope its definition must be resolved in.
    pub fn lookup_type_with_scope(&self, name: &str, scope: usize) -> Option<(usize, DataType)> {
        let mut current = Some(scope);
        while let Some(s) = current {
            if let Some(index) = self.0[s].type_index.get(name) {
                return self.0[s].types.get(*index).cloned().map(|t| (s, t));
            }
            current = self.0[s].parent;
        }
        None
    }

    /// Source span of the definition of type `name` as seen from `scope`.
    pub fn type_span(&self, name: &str, scope: usize) -> Option<Span> {
        let mut current = Some(scope);
        while let Some(s) = current {
            if let Some(index) = self.0[s].type_index.get(name) {
                return self.0[s].type_spans.get(*index).copied();
            }
            current = self.0[s].parent;
        }
        None
    }

    pub fn scope_count(&self) -> usize {
        self.0.len()
    }

    /// The number of symbols declared in `scope`: the size of the frame the
    /// interpreter creates when it enters the scope.
    pub fn slot_count(&self, scope: usize) -> usize {
        self.0.get(scope).map_or(0, |s| s.data.len())
    }

    /// If the symbol at `index` is a built-in method, which one and its
    /// parameters (`self` first).
    pub fn builtin_at(&self, index: &(usize, usize)) -> Option<(&BuiltinMethod, &[Param])> {
        let func = match self.get_symbol_value(index)? {
            Expr::Lambda { value, .. } => value,
            Expr::DefineFunction { value, .. } => match value.as_ref() {
                Expr::Lambda { value, .. } => value,
                _ => return None,
            },
            _ => return None,
        };
        func.builtin
            .as_ref()
            .map(|builtin| (builtin, func.params.as_slice()))
    }

    /// Every user-visible symbol across all scopes, as `(name, type)`, for
    /// language-server completion. Deduplicated by name (first occurrence wins).
    /// Method symbols (named `Type.method`) are excluded — those are offered via
    /// member completion after `.`, not as bare identifiers; see
    /// [`SymbolTable::method_symbols`].
    ///
    /// Note this is scope-blind: it returns symbols from *every* scope, not just
    /// the ones reachable from a given cursor position. Narrowing it would need
    /// source spans on scopes, which blocks don't carry yet.
    pub fn all_symbols(&self) -> Vec<(String, DataType)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (scope_id, scope) in self.0.iter().enumerate() {
            // Walk symbols in definition order so the result is deterministic
            // (`name` is a HashMap keyed by symbol id).
            for sym_id in 0..scope.data.len() {
                let Some(name) = scope.name.get(&sym_id) else {
                    continue;
                };
                if name.contains('.') {
                    continue;
                }
                if seen.insert(name.clone()) {
                    let ty = self
                        .get_symbol_type(&(scope_id, sym_id))
                        .unwrap_or(DataType::Unsolved);
                    out.push((name.clone(), ty));
                }
            }
        }
        out
    }

    /// Method symbols across all scopes as `(owning type, method name, type)`.
    ///
    /// These are stored under a dotted `Type.method` name. Covers both
    /// user-defined methods (`function Str.exclaim(): Str { … }`) and the
    /// built-ins seeded by [`SymbolTable::add_builtins`], so the language server
    /// can offer everything callable after a `.`. Deduplicated by dotted name.
    pub fn method_symbols(&self) -> Vec<(String, String, DataType)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (scope_id, scope) in self.0.iter().enumerate() {
            for sym_id in 0..scope.data.len() {
                let Some(name) = scope.name.get(&sym_id) else {
                    continue;
                };
                let Some((type_name, method_name)) = name.split_once('.') else {
                    continue;
                };
                if type_name.is_empty() || method_name.is_empty() {
                    continue;
                }
                if seen.insert(name.clone()) {
                    let ty = self
                        .get_symbol_type(&(scope_id, sym_id))
                        .unwrap_or(DataType::Unsolved);
                    out.push((type_name.to_string(), method_name.to_string(), ty));
                }
            }
        }
        out
    }

    /// User-defined types across all scopes, in definition order and
    /// deduplicated by name. Used by editor features that cannot retain this
    /// non-thread-safe table between requests.
    pub fn all_types(&self) -> Vec<(String, DataType)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for scope in &self.0 {
            for type_id in 0..scope.types.len() {
                let Some((name, _)) = scope.type_index.iter().find(|(_, id)| **id == type_id)
                else {
                    continue;
                };
                if seen.insert(name.clone()) {
                    out.push((name.clone(), scope.types[type_id].clone()));
                }
            }
        }
        out
    }

    /// Declare `name` in `scope` with compile-time value `value`. The symbol's
    /// type starts as the value's declared type: the annotation of a `Let`, the
    /// signature of a `Lambda`; `Unsolved` otherwise, until the analyser sets it.
    pub fn add_symbol(
        &mut self,
        name: &str,
        value: Expr,
        scope: usize,
    ) -> Result<usize, CompileError> {
        self.0[scope].add(name, value)
    }

    /// Record the checked type of a symbol.
    pub fn set_symbol_type(&mut self, index: &(usize, usize), data_type: DataType) {
        if let Some(slot) = self
            .0
            .get_mut(index.0)
            .and_then(|s| s.symbol_types.get_mut(index.1))
        {
            *slot = data_type;
        }
    }

    pub fn update_compiletime_symbol_value(&mut self, value: Expr, index: &(usize, usize)) {
        self.0[index.0].data[index.1] = value;
    }

    pub fn get_compiletime_value(&self, index: &(usize, usize)) -> Option<Expr> {
        Some(self.0.get(index.0)?.data.get(index.1)?.clone())
    }

    pub fn get_symbol_value(&self, index: &(usize, usize)) -> Option<&Expr> {
        self.0.get(index.0)?.data.get(index.1)
    }

    /// The name a symbol was declared under.
    pub fn symbol_name(&self, index: &(usize, usize)) -> Option<&str> {
        self.0.get(index.0)?.name.get(&index.1).map(|s| s.as_str())
    }

    /// The checked type of a symbol; `None` only for an index that does not
    /// exist. `Unsolved` means the analyser has not (or could not) type it.
    pub fn get_symbol_type(&self, index: &(usize, usize)) -> Option<DataType> {
        self.0.get(index.0)?.symbol_types.get(index.1).cloned()
    }

    /// Symbols whose checked type is still (partly) `Unsolved`, as
    /// `(name, span of the declaration)`. Empty after a successful analysis.
    pub fn unresolved_symbols(&self) -> Vec<(String, Span)> {
        self.unresolved_symbols_since(&Checkpoint {
            scopes: 0,
            symbols: Vec::new(),
            types: Vec::new(),
        })
    }

    /// Like [`SymbolTable::unresolved_symbols`], restricted to the symbols
    /// added after `checkpoint` was taken — those an analysis pass is
    /// responsible for. (A REPL table may keep placeholders of statements
    /// that failed earlier; they are the REPL's to roll back.)
    pub fn unresolved_symbols_since(&self, checkpoint: &Checkpoint) -> Vec<(String, Span)> {
        let mut out = Vec::new();
        for (scope_id, scope) in self.0.iter().enumerate() {
            let first_new = if scope_id < checkpoint.scopes {
                checkpoint.symbols.get(scope_id).copied().unwrap_or(0)
            } else {
                0
            };
            for (slot, data_type) in scope.symbol_types.iter().enumerate().skip(first_new) {
                if crate::semantic::typecheck::contains_unsolved(data_type) {
                    let name = scope.name.get(&slot).cloned().unwrap_or_default();
                    let span = scope.data.get(slot).map(Expr::span).unwrap_or(Span::NONE);
                    out.push((name, span));
                }
            }
        }
        out
    }

    /// Whether the symbol is a function or method (as opposed to a variable).
    pub fn is_function(&self, index: &(usize, usize)) -> bool {
        matches!(
            self.get_symbol_value(index),
            Some(Expr::Lambda { .. } | Expr::DefineFunction { .. })
        )
    }

    pub fn is_mutable(&self, index: &(usize, usize)) -> bool {
        let expr = self
            .0
            .get(index.0)
            .and_then(|scope| scope.data.get(index.1));
        match expr {
            Some(Expr::Let { mutable, .. }) => *mutable,
            _ => false,
        }
    }

    /// Snapshot the table so a later [`SymbolTable::rollback`] can undo every
    /// scope, symbol and type definition added after this point. The REPL uses
    /// this to discard the effects of a statement that failed analysis.
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            scopes: self.0.len(),
            symbols: self.0.iter().map(|s| s.data.len()).collect(),
            types: self.0.iter().map(|s| s.types.len()).collect(),
        }
    }

    /// Restore the shape recorded by `checkpoint`: scopes created since are
    /// dropped, and symbols and types added since are removed from the scopes
    /// that remain. Values of pre-existing symbols are left as they are.
    pub fn rollback(&mut self, checkpoint: Checkpoint) {
        self.0.truncate(checkpoint.scopes);
        for (scope, (&symbols, &types)) in self
            .0
            .iter_mut()
            .zip(checkpoint.symbols.iter().zip(checkpoint.types.iter()))
        {
            scope.truncate(symbols, types);
        }
    }
}

impl Scope {
    pub fn new(parent: Option<usize>) -> Self {
        Self {
            parent,
            data: Vec::new(),
            types: Vec::new(),
            name: HashMap::new(),
            type_name: HashMap::new(),
            index: HashMap::new(),
            type_index: HashMap::new(),
            symbol_types: Vec::new(),
            type_spans: Vec::new(),
        }
    }

    pub fn get_index(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    /// The type a symbol starts with, read off its compile-time value.
    fn initial_type(value: &Expr) -> DataType {
        match value {
            Expr::Let { data_type, .. } => data_type.clone(),
            Expr::Lambda { value: func, .. } => function_type(func),
            Expr::DefineFunction { value, .. } => match value.as_ref() {
                Expr::Lambda { value: func, .. } => function_type(func),
                _ => DataType::Unsolved,
            },
            _ => DataType::Unsolved,
        }
    }

    pub fn add(&mut self, name: &str, value: Expr) -> Result<usize, CompileError> {
        if self.index.contains_key(name) {
            Err(CompileError::name(
                &format!("Symbol already defined in this scope: {name}"),
                Span::NONE,
            ))
        } else {
            self.symbol_types.push(Self::initial_type(&value));
            self.data.push(value);
            let new_index = self.data.len() - 1;
            self.index.insert(name.to_string(), new_index);
            self.name.insert(new_index, name.to_string());
            Ok(new_index)
        }
    }

    pub fn add_type(
        &mut self,
        name: &str,
        value: DataType,
        span: Span,
    ) -> Result<usize, CompileError> {
        if self.type_index.contains_key(name) {
            Err(CompileError::name(
                &format!("Type already defined in this scope: {name}"),
                Span::NONE,
            ))
        } else {
            self.types.push(value);
            self.type_spans.push(span);
            let new_index = self.types.len() - 1;
            self.type_index.insert(name.to_string(), new_index);
            self.type_name.insert(new_index, name.to_string());
            Ok(new_index)
        }
    }

    /// Drop every symbol from slot `symbols` on and every type from slot
    /// `types` on.
    fn truncate(&mut self, symbols: usize, types: usize) {
        for slot in symbols..self.data.len() {
            if let Some(name) = self.name.remove(&slot) {
                self.index.remove(&name);
            }
        }
        self.data.truncate(symbols);
        self.symbol_types.truncate(symbols);

        for slot in types..self.types.len() {
            if let Some(name) = self.type_name.remove(&slot) {
                self.type_index.remove(&name);
            }
        }
        self.types.truncate(types);
        self.type_spans.truncate(types);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::LiteralData;

    fn let_expr(name: &str, value: i64) -> Expr {
        Expr::Let {
            var_name: name.to_string(),
            data_type: DataType::Int,
            value: Box::new(Expr::literal(LiteralData::Int(value))),
            index: (0, 0),
            mutable: false,
            span: Span::NONE,
        }
    }

    #[test]
    fn rollback_restores_scopes_symbols_and_types() {
        let mut table = SymbolTable::new();
        table.add_symbol("kept", let_expr("kept", 1), 0).unwrap();
        table
            .add_type("Kept", &DataType::Int, 0, Span::NONE)
            .unwrap();

        let checkpoint = table.checkpoint();

        table.add_symbol("gone", let_expr("gone", 2), 0).unwrap();
        table
            .add_type("Gone", &DataType::Str, 0, Span::NONE)
            .unwrap();
        let inner = table.create_scope(Some(0));
        table
            .add_symbol("inner", let_expr("inner", 3), inner)
            .unwrap();
        assert_eq!(table.scope_count(), 2);

        table.rollback(checkpoint);

        assert_eq!(table.scope_count(), 1);
        assert_eq!(table.find_index_reachable_from("kept", 0), Some((0, 0)));
        assert!(table.find_index_reachable_from("gone", 0).is_none());
        assert_eq!(table.lookup_type("Kept", 0), Some(DataType::Int));
        assert!(table.lookup_type("Gone", 0).is_none());
        assert_eq!(table.get_symbol_type(&(0, 0)), Some(DataType::Int));
        assert!(table.get_symbol_type(&(0, 1)).is_none());

        // The freed slots are reusable and a re-added name is not a duplicate.
        assert_eq!(table.add_symbol("gone", let_expr("gone", 4), 0).unwrap(), 1);
        table
            .add_type("Gone", &DataType::Bool, 0, Span::NONE)
            .unwrap();
        assert_eq!(table.lookup_type("Gone", 0), Some(DataType::Bool));
    }

    #[test]
    fn lookup_type_follows_the_parent_chain_not_scope_ids() {
        let mut table = SymbolTable::new();
        table
            .add_type("Outer", &DataType::Int, 0, Span::NONE)
            .unwrap();
        let sibling_a = table.create_scope(Some(0));
        let sibling_b = table.create_scope(Some(0));
        let nested_in_b = table.create_scope(Some(sibling_b));
        table
            .add_type("OnlyInA", &DataType::Str, sibling_a, Span::NONE)
            .unwrap();

        assert_eq!(table.lookup_type("Outer", nested_in_b), Some(DataType::Int));
        assert_eq!(table.lookup_type("OnlyInA", sibling_a), Some(DataType::Str));
        // Scope ids alone would make sibling A's type visible from B's subtree.
        assert!(table.lookup_type("OnlyInA", sibling_b).is_none());
        assert!(table.lookup_type("OnlyInA", nested_in_b).is_none());
        assert!(table.scope_is_within(nested_in_b, sibling_b));
        assert!(!table.scope_is_within(nested_in_b, sibling_a));
    }

    #[test]
    fn builtins_are_registered_with_parameters() {
        let mut table = SymbolTable::new();
        table.add_builtins().unwrap();
        for (type_name, method_name, _) in BuiltinMethod::ALL {
            let index = table
                .find_index_reachable_from(&format!("{type_name}.{method_name}"), 0)
                .unwrap_or_else(|| panic!("{type_name}.{method_name} not registered"));
            assert!(table.is_function(&index));
            assert!(matches!(
                table.get_symbol_type(&index),
                Some(DataType::Fn { .. })
            ));
        }
        // Registering twice is a no-op, not a duplicate-symbol error.
        table.add_builtins().unwrap();
    }
}
