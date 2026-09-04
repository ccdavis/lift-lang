//! Function and method rules: calls, method calls, lambdas and function
//! definitions.
//!
//! Lift calls name their arguments. A call to a declared function or method
//! (by dot syntax or UFCS, where the receiver is the argument named `self`)
//! binds each argument to the parameter of that name: unknown, duplicate and
//! missing names are errors, and each argument is checked against *its*
//! parameter. A call through an `Fn`-typed value is positional, because an
//! `Fn` type carries parameter types but no names; the argument names are
//! ignored.
//!
//! Built-in methods go through the same binding, with the receiver's element,
//! key and value types substituted into their registered signatures.

use super::symbol_processing::Signature;
use super::typecheck::{result_span, Checker};
use super::CompileError;
use crate::symboltable::function_type;
use crate::syntax::{DataType, Expr, Function, KeywordArg, Param, Span};

impl Checker<'_> {
    /// Type every argument value, once, in source order.
    fn check_args(
        &mut self,
        args: &mut [KeywordArg],
        scope: usize,
    ) -> Result<Vec<DataType>, CompileError> {
        args.iter_mut()
            .map(|arg| self.check(&mut arg.value, scope))
            .collect()
    }

    /// Bind keyword arguments to `params` by name and check each against its
    /// parameter. `callee` names the callee in messages ("function 'f'").
    pub(crate) fn bind_arguments(
        &self,
        callee: &str,
        params: &[Param],
        args: &[KeywordArg],
        arg_types: &[DataType],
        call_span: Span,
        scope: usize,
    ) -> Result<(), CompileError> {
        let mut seen: Vec<&str> = Vec::new();
        for (arg, arg_type) in args.iter().zip(arg_types) {
            let Some(param) = params.iter().find(|p| p.name == arg.name) else {
                let names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
                let message = if names.is_empty() {
                    format!(
                        "no parameter named '{}' in {callee}; it takes no arguments",
                        arg.name
                    )
                } else {
                    format!(
                        "no parameter named '{}' in {callee}; parameters are {}",
                        arg.name,
                        names.join(", ")
                    )
                };
                return Err(CompileError::name(&message, arg.span));
            };
            if seen.contains(&arg.name.as_str()) {
                return Err(CompileError::structure(
                    &format!("argument '{}' given more than once", arg.name),
                    arg.span,
                ));
            }
            seen.push(&arg.name);
            if matches!(arg_type, DataType::Unit) {
                return Err(CompileError::typecheck(
                    &format!(
                        "argument '{}' of {callee} has no value (type Unit)",
                        arg.name
                    ),
                    arg.value.span(),
                ));
            }
            self.compatible(
                &param.data_type,
                arg_type,
                scope,
                arg.value.span(),
                &format!("type mismatch for argument '{}' of {callee}", arg.name),
            )?;
        }

        let missing: Vec<String> = params
            .iter()
            .filter(|p| !seen.contains(&p.name.as_str()))
            .map(|p| format!("'{}'", p.name))
            .collect();
        match missing.len() {
            0 => Ok(()),
            1 => Err(CompileError::structure(
                &format!("missing argument {} for {callee}", missing[0]),
                call_span,
            )),
            _ => Err(CompileError::structure(
                &format!("missing arguments {} for {callee}", missing.join(", ")),
                call_span,
            )),
        }
    }

    /// A call through a value of type `fn_type` (`Fn(...)`): positional, since
    /// the type carries no parameter names.
    #[allow(clippy::too_many_arguments)]
    fn bind_positional(
        &self,
        fn_name: &str,
        fn_type: &DataType,
        param_types: &[DataType],
        args: &[KeywordArg],
        arg_types: &[DataType],
        call_span: Span,
        scope: usize,
    ) -> Result<(), CompileError> {
        if args.len() != param_types.len() {
            let plural = if param_types.len() == 1 { "" } else { "s" };
            return Err(CompileError::structure(
                &format!(
                    "function value '{fn_name}' of type {fn_type} takes {} argument{plural}, \
                     got {}; calls through a function value are positional",
                    param_types.len(),
                    args.len()
                ),
                call_span,
            ));
        }
        for (position, ((arg, arg_type), param_type)) in
            args.iter().zip(arg_types).zip(param_types).enumerate()
        {
            if matches!(arg_type, DataType::Unit) {
                return Err(CompileError::typecheck(
                    &format!(
                        "argument {} in call through function value '{fn_name}' \
                         has no value (type Unit)",
                        position + 1
                    ),
                    arg.value.span(),
                ));
            }
            self.compatible(
                param_type,
                arg_type,
                scope,
                arg.value.span(),
                &format!(
                    "type mismatch for argument {} in call through function value '{fn_name}'",
                    position + 1
                ),
            )?;
        }
        Ok(())
    }

    /// `f(x: 1)` — a call by name. It is one of: a struct literal (the name
    /// is a struct type; the node is rewritten to `StructLiteral`), a call to
    /// a declared function, a UFCS call to a method (the first argument is
    /// named `self`), or a call through an `Fn`-typed variable.
    pub(crate) fn call(&mut self, expr: &mut Expr, scope: usize) -> Result<DataType, CompileError> {
        let Expr::Call {
            fn_name,
            index,
            args,
            span,
        } = expr
        else {
            return Err(CompileError::internal(
                "call() on a non-call node",
                expr.span(),
            ));
        };
        let span = *span;

        if self.is_resolving() {
            if let Some(DataType::Struct(_)) = self.symbols().lookup_type(fn_name, scope) {
                let type_name = fn_name.clone();
                let mut fields = std::mem::take(args);
                let result = self.struct_fields(&type_name, &mut fields, span, scope);
                *expr = Expr::StructLiteral {
                    type_name: type_name.clone(),
                    fields: fields.into_iter().map(|a| (a.name, a.value)).collect(),
                    span,
                };
                return result.map(|()| DataType::TypeRef(type_name));
            }
        }

        let arg_types = self.check_args(args, scope)?;

        if self.is_resolving() {
            *index = match self.symbols().find_index_reachable_from(fn_name, scope) {
                Some(found) => found,
                None => {
                    let receiver = args.first().filter(|a| a.name == "self");
                    let Some(receiver) = receiver else {
                        return Err(CompileError::name(
                            &format!("use of undeclared or not yet declared function '{fn_name}'"),
                            span,
                        ));
                    };
                    self.find_method(&arg_types[0], fn_name, scope, receiver.value.span())?
                }
            };
        }
        let callee = *index;

        if self.symbols().is_function(&callee) {
            let signature = self.signature_at(&callee, fn_name, span)?;
            let description = if signature.is_method {
                format!("method '{fn_name}'")
            } else {
                format!("function '{fn_name}'")
            };
            let signature = if signature.builtin.is_some() {
                let Some(position) = args.iter().position(|a| a.name == "self") else {
                    return Err(CompileError::structure(
                        &format!(
                            "built-in {description} needs a receiver: \
                             call it as {fn_name}(self: value, ...)"
                        ),
                        span,
                    ));
                };
                let receiver_span = args[position].value.span();
                let receiver = self.resolve_head(&arg_types[position], scope, receiver_span)?;
                self.instantiate_builtin(&signature, &receiver, scope, receiver_span)?
            } else {
                signature
            };
            self.bind_arguments(
                &description,
                &signature.params,
                args,
                &arg_types,
                span,
                scope,
            )?;
            return Ok(signature.return_type);
        }

        // A variable holding a function value.
        self.check_capture(&callee, fn_name, span)?;
        let var_type = self.symbol_type(&callee, fn_name, span)?;
        match self.resolve(&var_type, scope, span)? {
            DataType::Fn {
                params,
                return_type,
            } => {
                self.bind_positional(fn_name, &var_type, &params, args, &arg_types, span, scope)?;
                Ok(*return_type)
            }
            _ => Err(CompileError::typecheck(
                &format!("'{fn_name}' is not a function; it has type {var_type}"),
                span,
            )),
        }
    }

    /// `receiver.name(args)` — the method is looked up in the receiver type's
    /// namespaces (alias first, then the underlying built-in type); the
    /// explicit arguments bind to the parameters after `self`.
    pub(crate) fn method_call(
        &mut self,
        receiver: &mut Expr,
        method_name: &str,
        fn_index: &mut (usize, usize),
        args: &mut [KeywordArg],
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let receiver_type = self.check(receiver, scope)?;
        let arg_types = self.check_args(args, scope)?;

        if self.is_resolving() {
            *fn_index = self.find_method(&receiver_type, method_name, scope, span)?;
        }

        let signature = self.signature_at(fn_index, method_name, span)?;
        let signature = if signature.builtin.is_some() {
            let head = self.resolve_head(&receiver_type, scope, receiver.span())?;
            self.instantiate_builtin(&signature, &head, scope, receiver.span())?
        } else {
            signature
        };
        self.bind_arguments(
            &format!("method '{method_name}'"),
            signature.explicit_params(),
            args,
            &arg_types,
            span,
            scope,
        )?;
        Ok(signature.return_type)
    }

    /// A lambda: its parameters become symbols of a new scope, its body is
    /// checked there under the closure rule, and the body's type must match
    /// the declared return type exactly. Its type is `Fn(params): return`.
    ///
    /// `signature_checked` is set by `define_function`, which validates the
    /// signature before declaring the function so recursive calls see it.
    pub(crate) fn lambda(
        &mut self,
        func: &mut Function,
        environment: &mut usize,
        span: Span,
        scope: usize,
        signature_checked: bool,
    ) -> Result<DataType, CompileError> {
        if self.is_resolving() && !signature_checked {
            self.check_signature(func, scope, span)?;
        }

        let env = match self.symbols_mut() {
            Some(symbols) => {
                let env = symbols.create_scope(Some(scope));
                *environment = env;
                env
            }
            None => *environment,
        };

        if let Some(symbols) = self.symbols_mut() {
            for param in &mut func.params {
                // Parameters are immutable unless declared `cpy`.
                let symbol = Expr::Let {
                    var_name: param.name.clone(),
                    data_type: param.data_type.clone(),
                    value: Box::new(Expr::Unit),
                    index: (0, 0),
                    mutable: param.copy,
                    span: param.span,
                };
                let slot = symbols
                    .add_symbol(&param.name, symbol, env)
                    .map_err(|e| e.or_span(param.span))?;
                param.index = (env, slot);
            }
        }

        let body_type = self.in_lambda(env, &mut func.body)?;
        self.compatible(
            &func.return_type,
            &body_type,
            scope,
            result_span(&func.body),
            "function body type does not match the declared return type",
        )?;
        Ok(function_type(func))
    }

    /// `function f(...): T { ... }` — declares `f` (before its body is
    /// checked, so it can call itself), then checks the body as a lambda.
    /// The definition has no value.
    pub(crate) fn define_function(
        &mut self,
        fn_name: &str,
        index: &mut (usize, usize),
        value: &mut Expr,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let Expr::Lambda {
            value: func,
            environment,
            span: lambda_span,
        } = &mut *value
        else {
            return Err(CompileError::internal(
                &format!("function '{fn_name}' has no lambda body"),
                span,
            ));
        };
        let lambda_span = *lambda_span;

        if !self.is_resolving() {
            self.lambda(func, environment, lambda_span, scope, true)?;
            return Ok(DataType::Unit);
        }

        let signature = self.check_signature(func, scope, span);
        *index = self.declare_function(fn_name, value, scope, span)?;
        if let Err(err) = signature {
            self.poison(*index);
            return Err(err);
        }

        let Expr::Lambda {
            value: func,
            environment,
            ..
        } = &mut *value
        else {
            unreachable!("checked above");
        };
        let checked = self.lambda(func, environment, lambda_span, scope, true);
        // Store the resolved lambda (scope, parameter indices, inner types)
        // as the function's compile-time value for the backends.
        if let Some(symbols) = self.symbols_mut() {
            symbols.update_compiletime_symbol_value(value.clone(), index);
        }
        checked?;
        Ok(DataType::Unit)
    }
}

impl Signature {
    /// The parameters a caller supplies explicitly: all of them, or all but
    /// `self` for a method called with dot syntax.
    pub(crate) fn explicit_params(&self) -> &[Param] {
        if self.is_method {
            &self.params[1..]
        } else {
            &self.params
        }
    }
}
