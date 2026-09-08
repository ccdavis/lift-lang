//! Declarations: registering and validating `type` definitions, declaring
//! functions and methods, looking methods up by receiver type, and
//! instantiating built-in method signatures for a receiver.

use std::collections::HashSet;

use super::typecheck::Checker;
use super::CompileError;
use crate::symboltable::{ELEMENT_PLACEHOLDER, KEY_PLACEHOLDER, VALUE_PLACEHOLDER};
use crate::syntax::{BuiltinMethod, DataType, Expr, Function, Param, Span};

/// What a call site needs to know about its callee: the parameters (with
/// names, for keyword binding), the declared return type, and whether the
/// callee is a method (whose first parameter is `self`) or a built-in.
#[derive(Clone, Debug)]
pub(crate) struct Signature {
    pub(crate) params: Vec<Param>,
    pub(crate) return_type: DataType,
    pub(crate) builtin: Option<BuiltinMethod>,
    pub(crate) is_method: bool,
}

impl Signature {
    pub(crate) fn of(func: &Function) -> Self {
        Self {
            params: func.params.clone(),
            return_type: func.return_type.clone(),
            builtin: func.builtin.clone(),
            is_method: func.receiver_type.is_some(),
        }
    }
}

/// The `self` type of a method declared on `receiver`: a built-in type by
/// its name, otherwise a reference to a user-defined type.
fn receiver_self_type(receiver: &str, span: Span) -> Result<DataType, CompileError> {
    Ok(match receiver {
        "Str" => DataType::Str,
        "Int" => DataType::Int,
        "Flt" => DataType::Flt,
        "Bool" => DataType::Bool,
        "Range" => DataType::Range,
        "List" | "Map" | "Set" => {
            return Err(CompileError::typecheck(
                &format!(
                    "cannot define a method on the generic type {receiver}; \
                     define it on a type alias such as `type Names = List of Str`"
                ),
                span,
            ))
        }
        custom => DataType::TypeRef(custom.to_string()),
    })
}

/// Replace the built-in placeholders (`T`, `K`, `V`) in a signature type with
/// the receiver's element, key and value types.
fn substitute(
    data_type: &DataType,
    element: Option<&DataType>,
    key: Option<&DataType>,
    value: Option<&DataType>,
) -> DataType {
    match data_type {
        DataType::TypeRef(name) if name == ELEMENT_PLACEHOLDER => {
            element.cloned().unwrap_or(DataType::Unsolved)
        }
        DataType::TypeRef(name) if name == KEY_PLACEHOLDER => {
            key.cloned().unwrap_or(DataType::Unsolved)
        }
        DataType::TypeRef(name) if name == VALUE_PLACEHOLDER => {
            value.cloned().unwrap_or(DataType::Unsolved)
        }
        DataType::List { element_type } => DataType::List {
            element_type: Box::new(substitute(element_type, element, key, value)),
        },
        DataType::Map {
            key_type,
            value_type,
        } => DataType::Map {
            key_type: Box::new(substitute(key_type, element, key, value)),
            value_type: Box::new(substitute(value_type, element, key, value)),
        },
        DataType::Fn {
            params,
            return_type,
        } => DataType::Fn {
            params: params
                .iter()
                .map(|p| crate::syntax::FnTypeParam {
                    name: p.name.clone(),
                    data_type: substitute(&p.data_type, element, key, value),
                    span: p.span,
                })
                .collect(),
            return_type: Box::new(substitute(return_type, element, key, value)),
        },
        other => other.clone(),
    }
}

impl Checker<'_> {
    // ------------------------------------------------------------------
    // Type definitions
    // ------------------------------------------------------------------

    /// Register every `type` definition in `body` in `scope`, in order, then
    /// validate each one. Registration precedes validation so definitions
    /// may refer to later ones; that is also what makes alias cycles
    /// possible, and they are reported here.
    pub(crate) fn define_types(&mut self, body: &mut [Expr], scope: usize) {
        if !self.is_resolving() {
            return;
        }
        let mut registered = Vec::new();
        for stmt in body.iter_mut() {
            if let Expr::DefineType {
                type_name,
                definition,
                index,
                span,
            } = stmt
            {
                match self.declare_type(type_name, definition, scope, *span) {
                    Ok(slot) => {
                        *index = (scope, slot);
                        registered.push((type_name.clone(), *span));
                    }
                    Err(err) => self.report(err.or_span(*span)),
                }
            }
        }
        for (name, span) in registered {
            if let Err(err) = self.validate_type(&name, scope, span) {
                self.poison_type(scope, &name);
                self.report(err.or_span(span));
            }
        }
    }

    /// Add the definition to the table. A type may not share its name with a
    /// function visible from `scope` (F-10); the later definition is the one
    /// reported, and since functions declared earlier in the same body are
    /// not yet in the table, that is always the type here.
    fn declare_type(
        &mut self,
        name: &str,
        definition: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<usize, CompileError> {
        if let Some(existing) = self.symbols().find_index_reachable_from(name, scope) {
            if self.symbols().is_function(&existing) {
                return Err(CompileError::name(
                    &format!("type '{name}' has the same name as function '{name}'"),
                    span,
                ));
            }
        }
        let Some(symbols) = self.symbols_mut() else {
            return Err(CompileError::internal(
                "declaring a type while read-only",
                span,
            ));
        };
        symbols.add_type(name, definition, scope, span)
    }

    /// Every type mentioned in the definition of `name` must resolve, a
    /// struct may not declare a field twice, and an alias chain may not
    /// loop back on itself.
    fn validate_type(&mut self, name: &str, scope: usize, span: Span) -> Result<(), CompileError> {
        let Some(definition) = self.symbols().lookup_type(name, scope) else {
            return Err(CompileError::internal(
                &format!("type '{name}' vanished after registration"),
                span,
            ));
        };
        match &definition {
            DataType::Struct(def) => {
                let mut seen = HashSet::new();
                for field in &def.fields {
                    if !seen.insert(field.name.as_str()) {
                        return Err(CompileError::structure(
                            &format!(
                                "field '{}' declared more than once in struct '{}'",
                                field.name, def.name
                            ),
                            field.span,
                        ));
                    }
                    if matches!(field.data_type, DataType::Unit) {
                        return Err(CompileError::typecheck(
                            &format!(
                                "field '{}' of struct '{}' cannot have type Unit",
                                field.name, def.name
                            ),
                            field.span,
                        ));
                    }
                    self.resolve(&field.data_type, scope, field.span)?;
                }
                Ok(())
            }
            DataType::Enum(def) => {
                if def.variants.is_empty() {
                    return Err(CompileError::structure(
                        &format!("enum '{}' must declare at least one variant", def.name),
                        span,
                    ));
                }
                let mut variants = HashSet::new();
                for variant in &def.variants {
                    if !variants.insert(variant.name.as_str()) {
                        return Err(CompileError::structure(
                            &format!(
                                "variant '{}' declared more than once in enum '{}'",
                                variant.name, def.name
                            ),
                            variant.span,
                        ));
                    }
                    let mut fields = HashSet::new();
                    for field in &variant.fields {
                        if !fields.insert(field.name.as_str()) {
                            return Err(CompileError::structure(
                                &format!(
                                    "field '{}' declared more than once in variant '{}.{}'",
                                    field.name, def.name, variant.name
                                ),
                                field.span,
                            ));
                        }
                        if matches!(field.data_type, DataType::Unit) {
                            return Err(CompileError::typecheck(
                                &format!(
                                    "field '{}' of variant '{}.{}' cannot have type Unit",
                                    field.name, def.name, variant.name
                                ),
                                field.span,
                            ));
                        }
                        self.resolve(&field.data_type, scope, field.span)?;
                    }
                }
                Ok(())
            }
            alias => {
                self.check_alias_cycle(name, alias, scope, span)?;
                self.resolve(alias, scope, span).map(|_| ())
            }
        }
    }

    /// Walk the alias chain starting at `name = alias`; a name seen twice is
    /// a cycle. Every member of the cycle is poisoned so it is reported once.
    fn check_alias_cycle(
        &mut self,
        name: &str,
        alias: &DataType,
        scope: usize,
        span: Span,
    ) -> Result<(), CompileError> {
        let mut trail: Vec<(usize, String)> = vec![(scope, name.to_string())];
        let mut current = alias.clone();
        let mut lookup_scope = scope;
        while let DataType::TypeRef(next) = &current {
            let Some((defining_scope, target)) =
                self.symbols().lookup_type_with_scope(next, lookup_scope)
            else {
                // Reported by `resolve` with the standard message.
                return Ok(());
            };
            if self.mentions_poisoned_type(&current, lookup_scope) {
                return Err(CompileError::silent());
            }
            if let Some(first) = trail
                .iter()
                .position(|(s, n)| *s == defining_scope && n == next)
            {
                let chain: Vec<&str> = trail[first..]
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .chain(std::iter::once(next.as_str()))
                    .collect();
                let message = format!("type alias cycle: {}", chain.join(" -> "));
                for (s, n) in &trail[first..] {
                    self.poison_type(*s, n);
                }
                return Err(CompileError::typecheck(&message, span));
            }
            trail.push((defining_scope, next.clone()));
            if matches!(target, DataType::Struct(_) | DataType::Enum(_)) {
                return Ok(());
            }
            current = target;
            lookup_scope = defining_scope;
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Functions and methods
    // ------------------------------------------------------------------

    /// Validate a function's signature and, for a method, insert its implicit
    /// `self` parameter. Parameter and return types are checked to resolve
    /// but kept as written, so a method declared to return an alias returns
    /// the alias.
    pub(crate) fn check_signature(
        &mut self,
        func: &mut Function,
        scope: usize,
        span: Span,
    ) -> Result<(), CompileError> {
        if let Some(receiver) = &func.receiver_type {
            let self_type = receiver_self_type(receiver, span)?;
            if let DataType::TypeRef(name) = &self_type {
                if self.symbols().lookup_type(name, scope).is_none() {
                    return Err(CompileError::name(
                        &format!("cannot define a method on unknown type '{name}'"),
                        span,
                    ));
                }
            }
            if let Some(explicit) = func.params.iter().find(|p| p.name == "self") {
                return Err(CompileError::structure(
                    "`self` is implicit in a method and cannot be declared as a parameter",
                    explicit.span,
                ));
            }
            func.params.insert(
                0,
                Param {
                    name: "self".to_string(),
                    data_type: self_type,
                    index: (0, 0),
                    copy: false,
                    span: Span::NONE,
                },
            );
        }

        let mut seen = HashSet::new();
        for param in &func.params {
            if !seen.insert(param.name.as_str()) {
                return Err(CompileError::structure(
                    &format!("parameter '{}' declared more than once", param.name),
                    param.span,
                ));
            }
            if matches!(param.data_type, DataType::Unit) {
                return Err(CompileError::typecheck(
                    &format!("parameter '{}' cannot have type Unit", param.name),
                    param.span,
                ));
            }
            let at = if param.span.is_none() {
                span
            } else {
                param.span
            };
            self.resolve(&param.data_type, scope, at)?;
        }
        self.resolve(&func.return_type, scope, span)?;
        Ok(())
    }

    /// Add the function symbol to `scope`. A function may not share its name
    /// with a type visible from `scope` (F-10); whichever of the two is
    /// defined later in the source is reported.
    pub(crate) fn declare_function(
        &mut self,
        fn_name: &str,
        lambda: &Expr,
        scope: usize,
        span: Span,
    ) -> Result<(usize, usize), CompileError> {
        if !fn_name.contains('.') && self.symbols().lookup_type(fn_name, scope).is_some() {
            let type_span = self
                .symbols()
                .type_span(fn_name, scope)
                .unwrap_or(Span::NONE);
            return Err(if type_span.start() > span.start() {
                CompileError::name(
                    &format!("type '{fn_name}' has the same name as function '{fn_name}'"),
                    type_span,
                )
            } else {
                CompileError::name(
                    &format!("function '{fn_name}' has the same name as type '{fn_name}'"),
                    span,
                )
            });
        }
        let Some(symbols) = self.symbols_mut() else {
            return Err(CompileError::internal(
                "declaring a function while read-only",
                span,
            ));
        };
        let slot = symbols
            .add_symbol(fn_name, lambda.clone(), scope)
            .map_err(|e| e.or_span(span))?;
        Ok((scope, slot))
    }

    /// Find method `method_name` for a receiver of `receiver_type`: the first
    /// of the receiver's namespaces (see [`super::method_namespace`]) that
    /// declares it.
    pub(crate) fn find_method(
        &self,
        receiver_type: &DataType,
        method_name: &str,
        scope: usize,
        span: Span,
    ) -> Result<(usize, usize), CompileError> {
        let namespaces = self.namespaces(receiver_type, scope, span)?;
        if namespaces.is_empty() {
            return Err(CompileError::typecheck(
                &format!("cannot call a method on a value of type {receiver_type}"),
                span,
            ));
        }
        for namespace in &namespaces {
            let full_name = format!("{namespace}.{method_name}");
            if let Some(index) = self.symbols().find_index_reachable_from(&full_name, scope) {
                return Ok(index);
            }
        }

        // Not found: say where a method of that name does exist, if anywhere,
        // since a method on an alias is not available on the underlying type.
        let mut elsewhere: Vec<String> = self
            .symbols()
            .method_symbols()
            .into_iter()
            .filter(|(_, name, _)| name == method_name)
            .map(|(owner, _, _)| owner)
            .collect();
        elsewhere.sort();
        elsewhere.dedup();
        let hint = match elsewhere.len() {
            0 => String::new(),
            1 => format!("; a method '{method_name}' exists on type {}", elsewhere[0]),
            _ => format!(
                "; a method '{method_name}' exists on types {}",
                elsewhere.join(", ")
            ),
        };
        Err(CompileError::name(
            &format!("no method '{method_name}' on type {receiver_type}{hint}"),
            span,
        ))
    }

    /// The signature of a built-in method for a particular receiver: its
    /// placeholders replaced by the receiver's element, key and value types.
    /// `receiver_type` is the head-resolved receiver type (see
    /// [`Checker::resolve_head`]); `receiver_span` locates receiver errors.
    pub(crate) fn instantiate_builtin(
        &self,
        signature: &Signature,
        receiver_type: &DataType,
        scope: usize,
        receiver_span: Span,
    ) -> Result<Signature, CompileError> {
        let (element, key, value) = match receiver_type {
            DataType::List { element_type } => (Some(element_type.as_ref()), None, None),
            DataType::Map {
                key_type,
                value_type,
            } => (None, Some(key_type.as_ref()), Some(value_type.as_ref())),
            _ => (None, None, None),
        };

        if signature.builtin == Some(BuiltinMethod::ListJoin) {
            let element = element.ok_or_else(|| {
                CompileError::internal("join() on a non-list receiver", receiver_span)
            })?;
            if !matches!(self.resolve(element, scope, receiver_span)?, DataType::Str) {
                return Err(CompileError::typecheck(
                    &format!("join() requires a List of Str, got {receiver_type}"),
                    receiver_span,
                ));
            }
        }

        let params = signature
            .params
            .iter()
            .map(|p| Param {
                data_type: substitute(&p.data_type, element, key, value),
                ..p.clone()
            })
            .collect();
        Ok(Signature {
            params,
            return_type: substitute(&signature.return_type, element, key, value),
            builtin: signature.builtin.clone(),
            is_method: signature.is_method,
        })
    }
}
