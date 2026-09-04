// Function and Method Type Checking
//
// Typing rules for calls, method calls, lambdas, and function definitions.
//
// Calls come in two shapes. A *direct* call resolves to a `DefineFunction` or
// `Lambda` in the symbol table and is checked against that function's declared
// parameters by keyword name. An *indirect* call resolves to a value of
// `Fn(...): T` type — typically a parameter holding a lambda — and is checked
// positionally, since `Fn` types carry no parameter names.

use super::typecheck::{typecheck, DEBUG};
use super::{resolve_type, types_compatible, types_compatible_with_resolution, CompileError};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, KeywordArg, Span};

/// A call by name: `f(x: 1)`. Handles both direct calls to declared functions
/// and indirect calls through an `Fn`-typed value.
pub(crate) fn call(
    fn_name: &str,
    index: &(usize, usize),
    args: &[KeywordArg],
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // Indirect call: the symbol resolves to a value of `Fn(...): T` type
    // (typically a parameter), not to a DefineFunction/Lambda. Validate
    // arg count and types against the Fn type's signature; positional
    // matching, since Fn types don't carry parameter names.
    if let Some(DataType::Fn {
        params: fn_params,
        return_type,
    }) = symbols.get_symbol_type(index)
    {
        if args.len() != fn_params.len() {
            return Err(CompileError::typecheck(
                &format!(
                    "Function {} (Fn type) expects {} arguments, got {}",
                    fn_name,
                    fn_params.len(),
                    args.len()
                ),
                span,
            ));
        }
        for (i, arg) in args.iter().enumerate() {
            let arg_type = typecheck(&arg.value, symbols, scope)?;
            let expected = &fn_params[i];
            if !matches!(expected, DataType::Unsolved) && !types_compatible(expected, &arg_type) {
                return Err(CompileError::typecheck(
                    &format!(
                        "argument {} type mismatch in call through Fn variable {}: \
                             expected {:?}, got {:?}",
                        i + 1,
                        fn_name,
                        expected,
                        arg_type
                    ),
                    arg.value.span(),
                ));
            }
        }
        return Ok(*return_type);
    }

    // Get function type from symbol table
    if let Some(fn_expr) = symbols.get_symbol_value(index) {
        // Extract the function from either DefineFunction or Lambda
        let func = match fn_expr {
            Expr::DefineFunction { value, .. } => match value.as_ref() {
                Expr::Lambda { value: f, .. } => f,
                _ => {
                    return Err(CompileError::typecheck(
                        &format!("{fn_name} is not a function"),
                        span,
                    ))
                }
            },
            Expr::Lambda { value: f, .. } => f,
            _ => {
                return Err(CompileError::typecheck(
                    &format!("{fn_name} is not a function"),
                    span,
                ))
            }
        };

        // Check if this is a UFCS call (method called with function syntax)
        // If the function has a receiver_type, it's a method
        let is_ufcs_call = func.receiver_type.is_some();

        let expected_arg_count = func.params.len();
        if args.len() != expected_arg_count {
            return Err(CompileError::typecheck(
                &format!(
                    "Function {} expects {} arguments, got {}",
                    fn_name,
                    expected_arg_count,
                    args.len()
                ),
                span,
            ));
        }

        for (i, arg) in args.iter().enumerate() {
            let arg_type = typecheck(&arg.value, symbols, scope)?;
            let expected_type = &func.params[i].data_type;
            if !matches!(expected_type, DataType::Unsolved) {
                // Resolve TypeRefs for proper compatibility checking
                let resolved_expected = if matches!(expected_type, DataType::TypeRef(_)) {
                    resolve_type(expected_type, symbols, scope)?
                } else {
                    expected_type.clone()
                };

                let resolved_arg = if matches!(&arg_type, DataType::TypeRef(_)) {
                    resolve_type(&arg_type, symbols, scope)?
                } else {
                    arg_type.clone()
                };

                if !types_compatible(&resolved_expected, &resolved_arg) {
                    // Special message for UFCS where first arg is self
                    let arg_num_display = if is_ufcs_call && i == 0 {
                        "receiver (self)".to_string()
                    } else if is_ufcs_call {
                        format!("argument {}", i)
                    } else {
                        format!("argument {}", i + 1)
                    };
                    return Err(CompileError::typecheck(
                        &format!(
                            "{} type mismatch: expected {:?}, got {:?}",
                            arg_num_display, expected_type, arg_type
                        ),
                        arg.value.span(),
                    ));
                }
            }
        }

        Ok(func.return_type.clone())
    } else {
        Err(CompileError::name(
            &format!("Undefined function: {fn_name}"),
            span,
        ))
    }
}

/// A method call: `receiver.name(args)`. Dispatches to a built-in when the
/// receiver's type has one by that name, otherwise to a user-defined method
/// whose implicit `self` parameter must match the receiver.
pub(crate) fn method_call(
    receiver: &Expr,
    method_name: &str,
    fn_index: &(usize, usize),
    args: &[KeywordArg],
    span: Span,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    if DEBUG {
        println!("DEBUG: typecheck MethodCall - receiver: {:?}", receiver);
    }
    // Type check the receiver
    let receiver_type = typecheck(receiver, symbols, scope)?;
    if DEBUG {
        println!(
            "DEBUG: typecheck MethodCall - receiver_type: {:?}",
            receiver_type
        );
    }

    // Resolve TypeRef for type checking (keep original for error messages)
    let resolved_receiver_type = if matches!(&receiver_type, DataType::TypeRef(_)) {
        resolve_type(&receiver_type, symbols, scope)?
    } else {
        receiver_type.clone()
    };

    // Check if it's a built-in method
    let type_name = match &resolved_receiver_type {
        DataType::Str => "Str",
        DataType::List { .. } => "List",
        DataType::Map { .. } => "Map",
        DataType::Int => "Int",
        DataType::Flt => "Flt",
        DataType::Bool => "Bool",
        DataType::Range(_) => "Range",
        _ => "",
    };
    let builtin_opt = if !type_name.is_empty() {
        crate::syntax::BuiltinMethod::from_name(type_name, method_name)
    } else {
        None
    };

    if let Some(builtin) = builtin_opt {
        use crate::syntax::BuiltinMethod;
        // Type check built-in methods and return their result type
        match builtin {
            // String methods returning Str
            BuiltinMethod::StrUpper | BuiltinMethod::StrLower | BuiltinMethod::StrTrim => {
                Ok(DataType::Str)
            }
            BuiltinMethod::StrSubstring | BuiltinMethod::StrReplace => Ok(DataType::Str),
            // String methods returning Bool
            BuiltinMethod::StrContains
            | BuiltinMethod::StrStartsWith
            | BuiltinMethod::StrEndsWith
            | BuiltinMethod::StrIsEmpty => Ok(DataType::Bool),
            // String split returns List of Str
            BuiltinMethod::StrSplit => Ok(DataType::List {
                element_type: Box::new(DataType::Str),
            }),
            // List first/last return element type
            BuiltinMethod::ListFirst | BuiltinMethod::ListLast => match resolved_receiver_type {
                DataType::List { element_type } => Ok(*element_type),
                _ => Err(CompileError::typecheck(
                    &format!(
                        "{} can only be called on List, got {:?}",
                        method_name, receiver_type
                    ),
                    receiver.span(),
                )),
            },
            // List methods returning Bool
            BuiltinMethod::ListContains | BuiltinMethod::ListIsEmpty => Ok(DataType::Bool),
            // List slice/reverse return same list type
            BuiltinMethod::ListSlice | BuiltinMethod::ListReverse => Ok(resolved_receiver_type),
            // List join returns Str
            BuiltinMethod::ListJoin => Ok(DataType::Str),
            // Map keys returns List of key_type
            BuiltinMethod::MapKeys => match resolved_receiver_type {
                DataType::Map { key_type, .. } => Ok(DataType::List {
                    element_type: key_type,
                }),
                _ => Ok(DataType::Unsolved),
            },
            // Map values returns List of value_type
            BuiltinMethod::MapValues => match resolved_receiver_type {
                DataType::Map { value_type, .. } => Ok(DataType::List {
                    element_type: value_type,
                }),
                _ => Ok(DataType::Unsolved),
            },
            // Map methods returning Bool
            BuiltinMethod::MapContainsKey | BuiltinMethod::MapIsEmpty => Ok(DataType::Bool),
        }
    } else if let Some(fn_expr) = symbols.get_symbol_value(fn_index) {
        // Extract the function from either DefineFunction or Lambda
        let func = match fn_expr {
            Expr::DefineFunction { value, .. } => match value.as_ref() {
                Expr::Lambda { value: f, .. } => f,
                _ => {
                    return Err(CompileError::typecheck(
                        &format!("{method_name} is not a method"),
                        span,
                    ))
                }
            },
            Expr::Lambda { value: f, .. } => f,
            _ => {
                return Err(CompileError::typecheck(
                    &format!("{method_name} is not a method"),
                    span,
                ))
            }
        };

        // For methods, first param is implicit self
        // Check that we have the right number of explicit args (params - 1 for self)
        let expected_arg_count = if func.receiver_type.is_some() {
            func.params.len().saturating_sub(1)
        } else {
            func.params.len()
        };

        if args.len() != expected_arg_count {
            return Err(CompileError::typecheck(
                &format!(
                    "Method {} expects {} arguments, got {}",
                    method_name,
                    expected_arg_count,
                    args.len()
                ),
                span,
            ));
        }

        // Check receiver type matches self parameter
        if func.receiver_type.is_some() && !func.params.is_empty() {
            let self_param_type = &func.params[0].data_type;

            // Resolve both types for comparison
            let resolved_self_type = if matches!(self_param_type, DataType::TypeRef(_)) {
                resolve_type(self_param_type, symbols, scope)?
            } else {
                self_param_type.clone()
            };

            if !types_compatible(&resolved_self_type, &resolved_receiver_type) {
                return Err(CompileError::typecheck(
                    &format!(
                        "Method receiver type mismatch: expected {:?}, got {:?}",
                        self_param_type, receiver_type
                    ),
                    receiver.span(),
                ));
            }
        }

        // Check explicit argument types (skip first param which is self)
        let param_offset = if func.receiver_type.is_some() { 1 } else { 0 };
        for (i, arg) in args.iter().enumerate() {
            let arg_type = typecheck(&arg.value, symbols, scope)?;
            let expected_type = &func.params[i + param_offset].data_type;

            // Resolve TypeRefs for comparison
            let resolved_expected = if matches!(expected_type, DataType::TypeRef(_)) {
                resolve_type(expected_type, symbols, scope)?
            } else {
                expected_type.clone()
            };
            let resolved_arg = if matches!(&arg_type, DataType::TypeRef(_)) {
                resolve_type(&arg_type, symbols, scope)?
            } else {
                arg_type.clone()
            };

            if !matches!(expected_type, DataType::Unsolved)
                && !types_compatible(&resolved_expected, &resolved_arg)
            {
                return Err(CompileError::typecheck(
                    &format!(
                        "Argument {} type mismatch: expected {:?}, got {:?}",
                        i + 1,
                        expected_type,
                        arg_type
                    ),
                    arg.value.span(),
                ));
            }
        }

        Ok(func.return_type.clone())
    } else {
        Err(CompileError::name(
            &format!("Unknown method: {method_name}"),
            span,
        ))
    }
}

/// A lambda used as a value — its type is `Fn(paramTypes...): returnType`.
/// The body is checked against the declared return type.
pub(crate) fn lambda(
    func: &crate::syntax::Function,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    // Type check the body in a new scope
    let body_type = typecheck(&func.body, symbols, scope)?;

    // Check return type matches if specified (resolve type aliases for comparison)
    if !matches!(func.return_type, DataType::Unsolved)
        && !types_compatible_with_resolution(&func.return_type, &body_type, symbols, scope)?
    {
        return Err(CompileError::typecheck(
            &format!(
                "Function body returns {body_type:?} but return type is {:?}",
                func.return_type
            ),
            result_span(&func.body),
        ));
    }

    // A Lambda *expression* (used as a value, e.g. passed as an
    // argument) has type `Fn(paramTypes...): returnType`.
    Ok(DataType::Fn {
        params: func.params.iter().map(|p| p.data_type.clone()).collect(),
        return_type: Box::new(func.return_type.clone()),
    })
}

/// Where a "wrong return type" error points: the expression whose value the
/// body yields — the last expression of a block — rather than the whole body.
fn result_span(body: &Expr) -> Span {
    match body {
        Expr::Block { body: stmts, .. } => match stmts.last() {
            Some(last) => result_span(last),
            None => body.span(),
        },
        _ => body.span(),
    }
}

/// `function f(...) { ... }` — checks the body; the definition itself has no
/// value.
pub(crate) fn define_function(
    value: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    typecheck(value, symbols, scope)?;
    Ok(DataType::Unsolved) // Function definitions don't return a value
}
