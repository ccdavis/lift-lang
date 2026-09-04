use crate::semantic::*;
use crate::symboltable::SymbolTable;
use crate::syntax::DataType;
use crate::syntax::Expr;
use crate::syntax::Function;
use crate::syntax::KeywordArg;
use crate::syntax::LiteralData;
use crate::syntax::Operator;
use crate::syntax::Span;
use std::collections::HashMap;
use std::error;
use std::error::Error;

// TODO this should eventually  store line numbers, columns in source and function names
#[derive(Debug, Clone)]
pub struct RuntimeError {
    stack: Option<Vec<String>>, // should be able to unwind the stack
    location: Option<(usize, usize)>,
    pub msg: String,
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stack_trace = if let Some(ref trace) = self.stack {
            trace.join("\n")
        } else {
            "\n".to_string()
        };

        if let Some((line, column)) = self.location {
            write!(f, "{}{}, {}: {}", &stack_trace, line, column, self.msg)
        } else {
            write!(f, "{}{}", &stack_trace, self.msg)
        }
    }
}
impl RuntimeError {
    pub fn new(msg: &str, location: Option<(usize, usize)>, stack: Option<Vec<String>>) -> Self {
        Self {
            msg: msg.to_string(),
            location,
            stack,
        }
    }
}

impl Error for RuntimeError {
    fn description(&self) -> &str {
        &self.msg
    }
}

pub type InterpreterResult = Result<Expr, Box<dyn error::Error>>;

impl Expr {
    pub fn prepare(&mut self, symbols: &mut SymbolTable) -> Result<(), Vec<CompileError>> {
        let mut errors = Vec::new();

        // Add built-in methods to the symbol table
        if let Err(err) = symbols.add_builtins() {
            errors.push(err);
        }

        // Analyze  parse tree to index symbols across scopes.
        //
        // If this fails we stop here rather than type checking anyway. Symbol
        // resolution leaves unresolved nodes holding their default `index:
        // (0, 0)`, which points at a *real* symbol (scope 0, symbol 0), so the
        // type checker would go on to read an unrelated type and report a
        // confidently wrong second error. One accurate error beats two.
        if let Err(ref msg) = add_symbols(self, symbols, 0) {
            errors.push(msg.clone());
            return Err(errors);
        }

        // Type check the expression tree
        let type_result = typecheck(self, symbols, 0);
        if let Err(ref msg) = type_result {
            errors.push(msg.clone());
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    // Receives a "prepared" parse tree and symbol table.
    pub fn interpret(&self, symbols: &mut SymbolTable, current_scope: usize) -> InterpreterResult {
        match self {
            Expr::Output { data, .. } => interpret_output(symbols, data, current_scope),
            Expr::Literal { .. } => Ok(self.clone()),
            Expr::RuntimeData(_) => Ok(self.clone()),
            Expr::Program {
                ref body,
                ref environment,
                ..
            } => interpret_program(symbols, body, *environment),
            Expr::Block {
                ref body,
                ref environment,
                ..
            } => interpret_block(symbols, body, *environment),
            Expr::Let {
                ref var_name,
                ref value,
                ref index,
                ref data_type,
                mutable: _,
                ..
            } => interpret_let(symbols, var_name, data_type, value, index),
            Expr::BinaryExpr {
                ref left,
                op,
                ref right,
                ..
            } => interpret_binary(symbols, left, op, right, current_scope),
            Expr::Variable {
                ref name,
                ref index,
                ..
            } => interpret_var(symbols, name, index),
            Expr::If {
                ref cond,
                ref then,
                ref final_else,
                ..
            } => interpret_if(symbols, cond, then, final_else, current_scope),
            Expr::While {
                ref cond, ref body, ..
            } => interpret_while(symbols, current_scope, cond, body),
            Expr::Call {
                ref fn_name,
                ref index,
                ref args,
                ..
            } => {
                // Generic call handling - works for both regular functions and UFCS method calls
                interpret_call(symbols, current_scope, fn_name, *index, args)
            }
            Expr::MethodCall {
                ref receiver,
                ref method_name,
                ref fn_index,
                ref args,
                ..
            } => {
                // Evaluate the receiver
                let receiver_value = receiver.interpret(symbols, current_scope)?;

                // Look up the method from the symbol table and extract builtin info
                let builtin_method = if let Some(fn_expr) = symbols.get_symbol_value(fn_index) {
                    match fn_expr {
                        Expr::DefineFunction { value, .. } => match value.as_ref() {
                            Expr::Lambda { value: func, .. } => func.builtin.clone(),
                            _ => None,
                        },
                        _ => None,
                    }
                } else {
                    return Err(Box::new(RuntimeError::new(
                        &format!("Method '{}' not found in symbol table", method_name),
                        None,
                        None,
                    )));
                };

                // Now handle the method call based on whether it's built-in or user-defined
                if let Some(builtin) = builtin_method {
                    // Evaluate all arguments
                    let mut evaluated_args = Vec::new();
                    for arg in args {
                        evaluated_args.push(arg.value.interpret(symbols, current_scope)?);
                    }

                    // Execute the built-in method
                    builtin
                        .execute(receiver_value, evaluated_args)
                        .map_err(|e| {
                            Box::new(RuntimeError::new(&e.to_string(), None, None))
                                as Box<dyn std::error::Error>
                        })
                } else {
                    // User-defined method - construct args with self
                    let mut all_args = vec![KeywordArg {
                        name: "self".to_string(),
                        value: receiver_value,
                        span: Span::NONE,
                    }];
                    all_args.extend_from_slice(args);

                    interpret_call(symbols, current_scope, method_name, *fn_index, &all_args)
                }
            }
            // A Lambda used as a value (passed as an arg, bound in a let, etc.)
            // is a first-class function value — it must NOT execute its body
            // here. Execution happens via interpret_call, which binds args into
            // the lambda's environment first. (Direct named-function calls go
            // through Expr::Call → interpret_call as well.)
            Expr::Lambda { .. } => Ok(self.clone()),
            Expr::DefineFunction { .. } => Ok(Expr::Unit), // The function got assigned in an earlier compiler pass
            Expr::DefineType { .. } => Ok(Expr::Unit), // The type definition was registered in an earlier compiler pass
            Expr::Unit => Ok(Expr::Unit),
            Expr::ListLiteral {
                ref data_type,
                ref data,
                ..
            } => {
                // Evaluate each element in the list and convert to runtime representation
                let mut evaluated_elements = Vec::new();
                for element in data {
                    evaluated_elements.push(element.interpret(symbols, current_scope)?);
                }
                Ok(Expr::RuntimeList {
                    data_type: data_type.clone(),
                    data: evaluated_elements,
                })
            }
            Expr::MapLiteral {
                ref key_type,
                ref value_type,
                ref data,
                ..
            } => {
                // Evaluate each value in the map and convert to runtime representation
                let mut evaluated_map = HashMap::new();
                for (key, value) in data {
                    let evaluated_value = value.interpret(symbols, current_scope)?;
                    evaluated_map.insert(key.clone(), evaluated_value);
                }
                Ok(Expr::RuntimeMap {
                    key_type: key_type.clone(),
                    value_type: value_type.clone(),
                    data: evaluated_map,
                })
            }
            Expr::StructLiteral {
                ref type_name,
                ref fields,
                ..
            } => {
                // Evaluate each field value and convert to runtime representation
                let mut evaluated_fields = HashMap::new();
                for (field_name, field_value) in fields {
                    let evaluated_value = field_value.interpret(symbols, current_scope)?;
                    evaluated_fields.insert(field_name.clone(), evaluated_value);
                }
                Ok(Expr::RuntimeStruct {
                    type_name: type_name.clone(),
                    fields: evaluated_fields,
                })
            }
            Expr::RuntimeList { .. } => Ok(self.clone()), // Already in runtime form
            Expr::RuntimeMap { .. } => Ok(self.clone()),  // Already in runtime form
            Expr::RuntimeStruct { .. } => Ok(self.clone()), // Already in runtime form
            Expr::FieldAccess {
                expr, field_name, ..
            } => {
                // 1. Evaluate the expression to get the struct
                let struct_value = expr.interpret(symbols, current_scope)?;

                // 2. Extract the field from the runtime struct
                match struct_value {
                    Expr::RuntimeStruct { fields, .. } => {
                        fields.get(field_name).cloned().ok_or_else(|| {
                            Box::new(RuntimeError::new(
                                &format!("Field '{}' not found in struct", field_name),
                                None,
                                None,
                            )) as Box<dyn Error>
                        })
                    }
                    _ => Err(Box::new(RuntimeError::new(
                        &format!("Cannot access field '{}' on non-struct value", field_name),
                        None,
                        None,
                    ))),
                }
            }
            Expr::Range { .. } => Ok(self.clone()), // Range is a value type
            Expr::Index { expr, index, .. } => {
                let evaluated_expr = expr.interpret(symbols, current_scope)?;
                let evaluated_index = index.interpret(symbols, current_scope)?;

                // Perform indexing based on expression type
                match &evaluated_expr {
                    Expr::RuntimeList { data, .. } => {
                        // For lists, index must be an integer
                        let index_value = match &evaluated_index {
                            Expr::Literal {
                                value: LiteralData::Int(i),
                                ..
                            }
                            | Expr::RuntimeData(LiteralData::Int(i)) => *i,
                            _ => {
                                return Err(Box::new(RuntimeError::new(
                                    "List index must be an integer",
                                    None,
                                    None,
                                )))
                            }
                        };

                        if index_value < 0 || index_value as usize >= data.len() {
                            return Err(Box::new(RuntimeError::new(
                                &format!(
                                    "Index {} out of bounds for list of length {}",
                                    index_value,
                                    data.len()
                                ),
                                None,
                                None,
                            )));
                        }
                        Ok(data[index_value as usize].clone())
                    }
                    Expr::RuntimeMap { data, .. } => {
                        // For maps, convert the index to a KeyData
                        let key = match &evaluated_index {
                            Expr::Literal { value: lit, .. } | Expr::RuntimeData(lit) => {
                                match lit {
                                    LiteralData::Int(i) => crate::syntax::KeyData::Int(*i),
                                    LiteralData::Str(s) => crate::syntax::KeyData::Str(s.clone()),
                                    LiteralData::Bool(b) => crate::syntax::KeyData::Bool(*b),
                                    LiteralData::Flt(_) => {
                                        return Err(Box::new(RuntimeError::new(
                                            "Map keys cannot be of type Float",
                                            None,
                                            None,
                                        )))
                                    }
                                }
                            }
                            _ => {
                                return Err(Box::new(RuntimeError::new(
                                    "Map key must be a literal value",
                                    None,
                                    None,
                                )))
                            }
                        };

                        // Look up the key in the map
                        match data.get(&key) {
                            Some(value) => Ok(value.clone()),
                            None => Err(Box::new(RuntimeError::new(
                                &format!("Key {:?} not found in map", key),
                                None,
                                None,
                            ))),
                        }
                    }
                    _ => Err(Box::new(RuntimeError::new(
                        &format!("Cannot index into {:?}", evaluated_expr),
                        None,
                        None,
                    ))),
                }
            }
            Expr::UnaryExpr { op, expr, .. } => match op {
                Operator::Not => {
                    let evaluated = expr.interpret(symbols, current_scope)?;
                    match evaluated {
                        Expr::Literal {
                            value: LiteralData::Bool(b),
                            ..
                        }
                        | Expr::RuntimeData(LiteralData::Bool(b)) => {
                            Ok(Expr::RuntimeData(LiteralData::Bool(!b)))
                        }
                        _ => Err(Box::new(RuntimeError::new(
                            &format!(
                                "'not' operator requires a boolean value, got {:?}",
                                evaluated
                            ),
                            None,
                            None,
                        ))),
                    }
                }
                _ => {
                    return Err(Box::new(RuntimeError::new(
                        &format!("UnaryExpr operator {:?} not implemented", op),
                        None,
                        None,
                    )));
                }
            },
            Expr::Len { expr, .. } => {
                let evaluated = expr.interpret(symbols, current_scope)?;
                match evaluated {
                    Expr::RuntimeList { data, .. } => {
                        Ok(Expr::literal(LiteralData::Int(data.len() as i64)))
                    }
                    Expr::RuntimeMap { data, .. } => {
                        Ok(Expr::literal(LiteralData::Int(data.len() as i64)))
                    }
                    Expr::Literal {
                        value: LiteralData::Str(s),
                        ..
                    }
                    | Expr::RuntimeData(LiteralData::Str(s)) => {
                        // String length without quotes
                        let len = s.trim_matches('\'').len() as i64;
                        Ok(Expr::literal(LiteralData::Int(len)))
                    }
                    _ => Err(Box::new(RuntimeError::new(
                        &format!("len() requires a string, list, or map, got {:?}", evaluated),
                        None,
                        None,
                    ))),
                }
            }
            Expr::Assign {
                name: _,
                value,
                index,
                ..
            } => {
                // Evaluate the value expression
                let evaluated_value = value.interpret(symbols, current_scope)?;
                // Update the runtime value in the symbol table
                symbols.update_runtime_value(evaluated_value, index);
                // Assignment expressions return Unit
                Ok(Expr::Unit)
            }
            Expr::FieldAssign {
                expr: _,
                field_name,
                value,
                index,
                ..
            } => {
                // 1. Evaluate the value expression
                let new_value = value.interpret(symbols, current_scope)?;

                // 2. Get the current struct from the symbol table
                let current_struct = symbols.get_runtime_value(index).ok_or_else(|| {
                    Box::new(RuntimeError::new(
                        "Struct variable not found in symbol table",
                        None,
                        None,
                    )) as Box<dyn Error>
                })?;

                // 3. Clone the struct and update the field
                match current_struct {
                    Expr::RuntimeStruct {
                        type_name,
                        mut fields,
                    } => {
                        // Update the specific field
                        fields.insert(field_name.clone(), new_value);

                        // 4. Store the updated struct back to the symbol table
                        let updated_struct = Expr::RuntimeStruct { type_name, fields };
                        symbols.update_runtime_value(updated_struct, index);

                        // Field assignment returns Unit
                        Ok(Expr::Unit)
                    }
                    _ => Err(Box::new(RuntimeError::new(
                        "Cannot assign to field of non-struct value",
                        None,
                        None,
                    ))),
                }
            }
            _ => Err(Box::new(RuntimeError::new(
                &format!("interpret() not implemented for '{self:?}'"),
                None,
                None,
            ))),
        }
    }
} // impl

fn interpret_program(symbols: &mut SymbolTable, body: &Vec<Expr>, env: usize) -> InterpreterResult {
    interpret_body_or_block(symbols, body, env)
}

fn interpret_output(
    symbols: &mut SymbolTable,
    data: &Vec<Expr>,
    current_scope: usize,
) -> InterpreterResult {
    for e in data {
        let r = e.interpret(symbols, current_scope)?;
        print!("{r} ");
    }
    println!();
    Ok(Expr::Unit)
}

fn interpret_block(symbols: &mut SymbolTable, body: &Vec<Expr>, env: usize) -> InterpreterResult {
    interpret_body_or_block(symbols, body, env)
}

fn interpret_body_or_block(
    symbols: &mut SymbolTable,
    body: &Vec<Expr>,
    env: usize,
) -> InterpreterResult {
    let mut tmp_expr_result: InterpreterResult = Ok(Expr::Unit);
    for exp in body {
        tmp_expr_result = exp.interpret(symbols, env);
        if let Err(ref err) = tmp_expr_result {
            eprintln!("Runtime error: {err}");
            return tmp_expr_result;
        }
    }
    tmp_expr_result
}

fn interpret_let(
    symbols: &mut SymbolTable,
    _var_name: &str,
    _data_type: &DataType,
    value: &Expr,
    index: &(usize, usize),
) -> InterpreterResult {
    // The analysis phase has already placed the variable
    // in the current scope; here we only need to
    // evaluate the right-hand side.
    let current_scope = index.0;
    let result = value.interpret(symbols, current_scope)?;
    symbols.update_runtime_value(result, index);
    Ok(Expr::Unit)
}

fn interpret_call(
    symbols: &mut SymbolTable,
    current_scope: usize,
    fn_name: &str,
    index: (usize, usize),
    args: &[KeywordArg],
) -> InterpreterResult {
    // Indirect call: the symbol was a Fn-typed binding (typically a parameter)
    // and was bound at runtime to a Lambda value via positional argument
    // passing. Prefer the runtime value when it's a Lambda; fall back to the
    // compile-time value (DefineFunction / Lambda for ordinary calls).
    let runtime_lm = symbols.get_runtime_value(&index);
    let lm = if matches!(&runtime_lm, Some(Expr::Lambda { .. })) {
        runtime_lm.unwrap()
    } else {
        match symbols.get_compiletime_value(&index) {
            Some(expr) => expr,
            None => {
                return Err(Box::new(RuntimeError::new(
                    &format!(
                        "Can't find function definition for '{}' at index '{},{}'",
                        fn_name, index.0, index.1
                    ),
                    None,
                    None,
                )));
            }
        }
    };

    // Indirect calls (Fn-typed variables) bind args positionally because Fn
    // types don't carry parameter names. Detect this case by checking whether
    // the runtime value was a Lambda — for direct calls the args' names match
    // declared parameter names, but for indirect calls they may not.
    let is_indirect = matches!(&lm, Expr::Lambda { .. })
        && symbols
            .get_compiletime_value(&index)
            .as_ref()
            .map(|e| !matches!(e, Expr::Lambda { .. } | Expr::DefineFunction { .. }))
            .unwrap_or(true);

    if is_indirect {
        if let Expr::Lambda {
            value: ref func,
            environment,
            ..
        } = lm
        {
            if args.len() != func.params.len() {
                return Err(Box::new(RuntimeError::new(
                    &format!(
                        "Function {fn_name} (indirect) expects {} args, got {}",
                        func.params.len(),
                        args.len()
                    ),
                    None,
                    None,
                )));
            }
            // Evaluate args in the calling scope, then bind positionally to
            // the lambda's declared parameter slots.
            let evaluated: Vec<Expr> = args
                .iter()
                .map(|a| a.value.interpret(symbols, current_scope))
                .collect::<Result<_, _>>()?;
            for (param, arg_value) in func.params.iter().zip(evaluated) {
                if let Some(slot) = symbols.get_index_in_scope(&param.name, environment) {
                    symbols.update_runtime_value(arg_value, &(environment, slot));
                } else {
                    return Err(Box::new(RuntimeError::new(
                        &format!(
                            "indirect call to {fn_name}: cannot bind parameter '{}'",
                            param.name
                        ),
                        None,
                        None,
                    )));
                }
            }
            return interpret_lambda(symbols, func, environment);
        }
    }

    // If the call has any arguments we have to  evaluate them in the current scope before passing to the
    // lambda  (by updating the lambda's  environment with their values.)
    // If the call has no arguments, the expression bound to this "function" doesn't need to be a lambda;
    // we just evaluate it in the function's captured scope (the index).
    match lm {
        Expr::DefineFunction { value, .. } => {
            // Unwrap the Lambda from DefineFunction
            match value.as_ref() {
                Expr::Lambda {
                    value: func,
                    environment,
                    ..
                } => {
                    // Check if this is a built-in method
                    if let Some(ref builtin) = func.builtin {
                        if args.len() != func.params.len() {
                            return Err(Box::new(RuntimeError::new(
                                &format!(
                                    "Function {fn_name} called with wrong number of arguments"
                                ),
                                None,
                                None,
                            )));
                        }

                        // Evaluate all arguments
                        let mut evaluated_args = Vec::new();
                        let mut receiver = None;

                        for (i, a) in args.iter().enumerate() {
                            let arg_value = a.value.interpret(symbols, current_scope)?;

                            // First argument should be "self" for methods
                            if i == 0 && a.name == "self" {
                                receiver = Some(arg_value);
                            } else {
                                evaluated_args.push(arg_value);
                            }
                        }

                        if let Some(recv) = receiver {
                            // Execute built-in method
                            builtin.execute(recv, evaluated_args).map_err(|e| {
                                Box::new(RuntimeError::new(&e.to_string(), None, None))
                                    as Box<dyn std::error::Error>
                            })
                        } else {
                            Err(Box::new(RuntimeError::new(
                                &format!(
                                    "Built-in method {fn_name} called without 'self' argument"
                                ),
                                None,
                                None,
                            )))
                        }
                    } else {
                        // Regular user-defined function
                        if args.len() != func.params.len() {
                            return Err(Box::new(RuntimeError::new(
                                &format!(
                                    "Function {fn_name} called with wrong number of arguments"
                                ),
                                None,
                                None,
                            )));
                        }

                        for a in args {
                            let arg_value = a.value.interpret(symbols, current_scope)?;

                            if let Some(assign_to_index) =
                                symbols.get_index_in_scope(&a.name, *environment)
                            {
                                symbols.update_runtime_value(
                                    arg_value,
                                    &(*environment, assign_to_index),
                                );
                            } else {
                                return Err(Box::new(RuntimeError::new(
                                    &format!(
                                        "Argument '{}' does not match any function parameter",
                                        a.name
                                    ),
                                    None,
                                    None,
                                )));
                            }
                        }

                        interpret_lambda(symbols, func, *environment)
                    }
                }
                _ => Err(Box::new(RuntimeError::new(
                    &format!("Expected Lambda inside DefineFunction for {fn_name}"),
                    None,
                    None,
                ))),
            }
        }
        Expr::Lambda {
            value, environment, ..
        } => {
            // Check if this is a built-in method
            if let Some(ref builtin) = value.builtin {
                if args.len() != value.params.len() {
                    return Err(Box::new(RuntimeError::new(
                        &format!("Function {fn_name} called with wrong number of arguments"),
                        None,
                        None,
                    )));
                }

                // Evaluate all arguments
                let mut evaluated_args = Vec::new();
                let mut receiver = None;

                for (i, a) in args.iter().enumerate() {
                    let arg_value = a.value.interpret(symbols, current_scope)?;

                    // First argument should be "self" for methods
                    if i == 0 && a.name == "self" {
                        receiver = Some(arg_value);
                    } else {
                        evaluated_args.push(arg_value);
                    }
                }

                if let Some(recv) = receiver {
                    // Execute built-in method
                    builtin.execute(recv, evaluated_args).map_err(|e| {
                        Box::new(RuntimeError::new(&e.to_string(), None, None))
                            as Box<dyn std::error::Error>
                    })
                } else {
                    Err(Box::new(RuntimeError::new(
                        &format!("Built-in method {fn_name} called without 'self' argument"),
                        None,
                        None,
                    )))
                }
            } else {
                // Regular user-defined function
                if args.len() != value.params.len() {
                    return Err(Box::new(RuntimeError::new(
                        &format!("Function {fn_name} called with wrong number of arguments"),
                        None,
                        None,
                    )));
                }

                for a in args {
                    let arg_value = a.value.interpret(symbols, current_scope)?;

                    if let Some(assign_to_index) = symbols.get_index_in_scope(&a.name, environment)
                    {
                        symbols.update_runtime_value(arg_value, &(environment, assign_to_index));
                    } else {
                        return Err(Box::new(RuntimeError::new(
                            &format!(
                                "Argument '{}' does not match any function parameter",
                                a.name
                            ),
                            None,
                            None,
                        )));
                    }
                }

                interpret_lambda(symbols, &value, environment)
            }
        }
        _ => {
            if !args.is_empty() {
                return Err(Box::new(RuntimeError::new(
                    &format!(
                        "Function {} called with {} args but is not a lambda",
                        fn_name,
                        args.len()
                    ),
                    None,
                    None,
                )));
            }
            lm.interpret(symbols, current_scope)
        }
    }
}

fn interpret_lambda(
    symbols: &mut SymbolTable,
    value: &Function,
    environment: usize,
) -> InterpreterResult {
    value.body.interpret(symbols, environment)
}

fn interpret_var(
    symbols: &mut SymbolTable,
    _name: &str,
    index: &(usize, usize),
) -> InterpreterResult {
    // Optimization: Borrow instead of cloning, then only clone what we need
    let stored_value = symbols.borrow_runtime_value(*index);

    match stored_value {
        Expr::RuntimeData(d) => Ok(Expr::literal(d.clone())),
        _ => Ok(stored_value.clone()),
    }
}

// Given scopes in 'symbols', evaluate 'cond' within scope 'current_scope' as true or false
fn interprets_as_true(
    symbols: &mut SymbolTable,
    current_scope: usize,
    cond: &Expr,
) -> Result<bool, Box<dyn Error>> {
    match cond.interpret(symbols, current_scope)? {
        Expr::Literal {
            value: LiteralData::Bool(b),
            ..
        }
        | Expr::RuntimeData(LiteralData::Bool(b)) => Ok(b),
        other => Err(Box::new(RuntimeError::new(
            &format!("Can't use expression '{other:?}' as boolean"),
            None,
            None,
        ))),
    }
}

fn interpret_if(
    symbols: &mut SymbolTable,
    cond: &Expr,
    then: &Expr,
    final_else: &Expr,
    current_scope: usize,
) -> InterpreterResult {
    if interprets_as_true(symbols, current_scope, cond)? {
        then.interpret(symbols, current_scope)
    } else {
        final_else.interpret(symbols, current_scope)
    }
}

fn interpret_while(
    symbols: &mut SymbolTable,
    current_scope: usize,
    cond: &Expr,
    body: &Expr,
) -> InterpreterResult {
    while interprets_as_true(symbols, current_scope, cond)? {
        body.interpret(symbols, current_scope)?;
    }
    Ok(Expr::Unit)
}

impl LiteralData {
    fn apply_binary_operator(&self, rhs: &LiteralData, op: &Operator) -> InterpreterResult {
        use LiteralData::*;
        use Operator::*;

        let result = match (op, self, rhs) {
            (Add, Int(l), Int(r)) => Int(l + r),
            (Add, Flt(l), Flt(r)) => Flt(l + r),
            // Int→Flt promotion for Add
            (Add, Flt(l), Int(r)) => Flt(l + (*r as f64)),
            (Add, Int(l), Flt(r)) => Flt((*l as f64) + r),
            (Add, Str(l), Str(r)) => {
                // Optimized string concatenation: pre-allocate with capacity
                let l_content = l.trim_matches('\'');
                let r_content = r.trim_matches('\'');
                let mut result = String::with_capacity(l_content.len() + r_content.len() + 2);
                result.push('\'');
                result.push_str(l_content);
                result.push_str(r_content);
                result.push('\'');
                LiteralData::Str(result.into())
            }
            (Sub, Int(l), Int(r)) => Int(l - r),
            (Sub, Flt(l), Flt(r)) => Flt(l - r),
            // Int→Flt promotion for Sub
            (Sub, Flt(l), Int(r)) => Flt(l - (*r as f64)),
            (Sub, Int(l), Flt(r)) => Flt((*l as f64) - r),
            (Mul, Int(l), Int(r)) => Int(l * r),
            (Mul, Flt(l), Flt(r)) => Flt(l * r),
            // Int→Flt promotion for Mul
            (Mul, Flt(l), Int(r)) => Flt(l * (*r as f64)),
            (Mul, Int(l), Flt(r)) => Flt((*l as f64) * r),
            (Div, Int(_), Int(r)) if *r == 0 => {
                return Err(RuntimeError::new("Division by zero", None, None).into());
            }
            (Div, Int(l), Int(r)) => Int(l / r),
            (Div, Flt(l), Flt(r)) => Flt(l / r),
            // Int→Flt promotion for Div
            (Div, Flt(l), Int(r)) => Flt(l / (*r as f64)),
            (Div, Int(l), Flt(r)) => Flt((*l as f64) / r),

            (Gt, Int(l), Int(r)) => Bool(l > r),
            (Gt, Flt(l), Flt(r)) => Bool(l > r),
            // Int→Flt promotion for Gt
            (Gt, Flt(l), Int(r)) => Bool(l > &(*r as f64)),
            (Gt, Int(l), Flt(r)) => Bool(&(*l as f64) > r),

            (Lt, Int(l), Int(r)) => Bool(l < r),
            (Lt, Flt(l), Flt(r)) => Bool(l < r),
            // Int→Flt promotion for Lt
            (Lt, Flt(l), Int(r)) => Bool(l < &(*r as f64)),
            (Lt, Int(l), Flt(r)) => Bool(&(*l as f64) < r),

            (Gte, Int(l), Int(r)) => Bool(l >= r),
            (Gte, Flt(l), Flt(r)) => Bool(l >= r),
            // Int→Flt promotion for Gte
            (Gte, Flt(l), Int(r)) => Bool(l >= &(*r as f64)),
            (Gte, Int(l), Flt(r)) => Bool(&(*l as f64) >= r),

            (Lte, Int(l), Int(r)) => Bool(l <= r),
            (Lte, Flt(l), Flt(r)) => Bool(l <= r),
            // Int→Flt promotion for Lte
            (Lte, Flt(l), Int(r)) => Bool(l <= &(*r as f64)),
            (Lte, Int(l), Flt(r)) => Bool(&(*l as f64) <= r),

            (Eq, Int(l), Int(r)) => Bool(l == r),
            (Eq, Flt(l), Flt(r)) => Bool(l == r),
            // Int→Flt promotion for Eq
            (Eq, Flt(l), Int(r)) => Bool(l == &(*r as f64)),
            (Eq, Int(l), Flt(r)) => Bool(&(*l as f64) == r),
            (Eq, Bool(l), Bool(r)) => Bool(l == r),
            (Eq, Str(ref l), Str(ref r)) => Bool(l == r),

            (Neq, Int(l), Int(r)) => Bool(l != r),
            (Neq, Flt(l), Flt(r)) => Bool(l != r),
            // Int→Flt promotion for Neq
            (Neq, Flt(l), Int(r)) => Bool(l != &(*r as f64)),
            (Neq, Int(l), Flt(r)) => Bool(&(*l as f64) != r),
            (Neq, Bool(l), Bool(r)) => Bool(l != r),
            (Neq, Str(l), Str(r)) => Bool(l != r),
            (And, Bool(l), Bool(r)) => Bool(*l && *r),
            (Or, Bool(l), Bool(r)) => Bool(*l || *r),
            _ => {
                // The type checker and parser should have prevented us from
                // reaching this point.
                let msg = format!("{op:?} not allowed on {self:?},{rhs:?}");
                return Err(RuntimeError::new(&msg, None, None).into());
            }
        };
        Ok(Expr::literal(result))
    }
}

fn interpret_binary(
    symbols: &mut SymbolTable,
    left: &Expr,
    op: &Operator,
    right: &Expr,
    current_scope: usize,
) -> InterpreterResult {
    // Special handling for Range operator
    if matches!(op, Operator::Range) {
        let left_val = left.interpret(symbols, current_scope)?;
        let right_val = right.interpret(symbols, current_scope)?;

        match (left_val, right_val) {
            (
                Expr::Literal {
                    value: LiteralData::Int(start),
                    ..
                },
                Expr::Literal {
                    value: LiteralData::Int(end),
                    ..
                },
            ) => {
                return Ok(Expr::Range {
                    start: LiteralData::Int(start),
                    end: LiteralData::Int(end),
                    span: Span::NONE,
                });
            }
            _ => {
                return Err(RuntimeError::new(
                    "Range operator '..' requires integer operands",
                    None,
                    None,
                )
                .into());
            }
        }
    }

    let mut error: Option<RuntimeError> = None;
    let mut result: InterpreterResult = Ok(Expr::Unit);

    // This is repetaative because we are optimizing for the case where the expressions
    // are literal values (primary expressions) and don't need to be interpreted.
    // This saves a clone().
    match (left, right) {
        // FAST PATH: Variable × Variable (most common case in loops)
        // Avoids full interpret() calls and directly accesses runtime values
        (Expr::Variable { index: l_idx, .. }, Expr::Variable { index: r_idx, .. }) => {
            let l_val = symbols.borrow_runtime_value(*l_idx);
            let r_val = symbols.borrow_runtime_value(*r_idx);

            match (l_val, r_val) {
                (Expr::RuntimeData(l_data), Expr::RuntimeData(r_data))
                | (Expr::Literal { value: l_data, .. }, Expr::RuntimeData(r_data))
                | (Expr::RuntimeData(l_data), Expr::Literal { value: r_data, .. })
                | (Expr::Literal { value: l_data, .. }, Expr::Literal { value: r_data, .. }) => {
                    result = l_data.apply_binary_operator(r_data, op);
                }
                // Handle list concatenation for Variable × Variable
                (
                    Expr::RuntimeList {
                        data_type: dt1,
                        data: data1,
                    },
                    Expr::RuntimeList {
                        data_type: _dt2,
                        data: data2,
                    },
                ) if matches!(op, Operator::Add) => {
                    let mut new_data = Vec::with_capacity(data1.len() + data2.len());
                    new_data.extend(data1.iter().cloned());
                    new_data.extend(data2.iter().cloned());
                    result = Ok(Expr::RuntimeList {
                        data_type: dt1.clone(),
                        data: new_data,
                    });
                }
                // Handle struct comparison for Variable × Variable
                (
                    Expr::RuntimeStruct {
                        type_name: type1,
                        fields: fields1,
                    },
                    Expr::RuntimeStruct {
                        type_name: type2,
                        fields: fields2,
                    },
                ) if matches!(op, Operator::Eq | Operator::Neq) => {
                    let structs_equal = if type1 != type2 {
                        false
                    } else if fields1.len() != fields2.len() {
                        false
                    } else {
                        fields1.iter().all(|(field_name, field_value1)| {
                            if let Some(field_value2) = fields2.get(field_name) {
                                compare_exprs_for_equality(field_value1, field_value2)
                            } else {
                                false
                            }
                        })
                    };

                    let comparison_result = if matches!(op, Operator::Eq) {
                        structs_equal
                    } else {
                        !structs_equal
                    };

                    result = Ok(Expr::RuntimeData(LiteralData::Bool(comparison_result)));
                }
                _ => {
                    let msg = format!(
                        "Variables must contain literal values for binary operations. Got {:?} and {:?}",
                        l_val, r_val
                    );
                    error = Some(RuntimeError::new(&msg, None, None));
                }
            }
        }
        (Expr::Literal { value: l_value, .. }, Expr::Literal { value: r_value, .. }) => {
            result = l_value.apply_binary_operator(r_value, op)
        }
        (_, Expr::Literal { value: r_value, .. }) => {
            match left.interpret(symbols, current_scope)? {
                Expr::Literal {
                    value: ref l_value, ..
                }
                | Expr::RuntimeData(ref l_value) => {
                    result = l_value.apply_binary_operator(r_value, op);
                }
                _ => {
                    let msg = format!(
                        "Result of {left:?} isn't a simple primary expression. Cannot apply {op:?} to it."
                    );
                    error = Some(RuntimeError::new(&msg, None, None));
                }
            }
        }
        (Expr::Literal { value: l_value, .. }, _) => {
            match right.interpret(symbols, current_scope)? {
                Expr::Literal {
                    value: ref r_value, ..
                }
                | Expr::RuntimeData(ref r_value) => {
                    result = l_value.apply_binary_operator(r_value, op);
                }
                _ => {
                    let msg = format!(
                        "Result of {right:?} isn't a simple primary expression. Cannot apply {op:?} to it."
                    );
                    error = Some(RuntimeError::new(&msg, None, None));
                }
            }
        }
        (_, _) => {
            let l_value = left.interpret(symbols, current_scope)?;
            let r_value = right.interpret(symbols, current_scope)?;
            match (&l_value, &r_value) {
                (
                    Expr::Literal {
                        value: ref l_data, ..
                    }
                    | Expr::RuntimeData(ref l_data),
                    Expr::Literal {
                        value: ref r_data, ..
                    }
                    | Expr::RuntimeData(ref r_data),
                ) => {
                    result = l_data.apply_binary_operator(r_data, op);
                }
                // Handle struct comparisons (only = and <>)
                (
                    Expr::RuntimeStruct {
                        type_name: type1,
                        fields: fields1,
                    },
                    Expr::RuntimeStruct {
                        type_name: type2,
                        fields: fields2,
                    },
                ) => {
                    match op {
                        Operator::Eq | Operator::Neq => {
                            // Structs are equal if they have the same type and all fields match
                            let structs_equal = if type1 != type2 {
                                // Different types are never equal
                                false
                            } else if fields1.len() != fields2.len() {
                                // Different number of fields
                                false
                            } else {
                                // Check all fields match
                                fields1.iter().all(|(field_name, field_value1)| {
                                    if let Some(field_value2) = fields2.get(field_name) {
                                        // Recursively compare field values
                                        compare_exprs_for_equality(field_value1, field_value2)
                                    } else {
                                        false
                                    }
                                })
                            };

                            let comparison_result = if matches!(op, Operator::Eq) {
                                structs_equal
                            } else {
                                !structs_equal
                            };

                            result = Ok(Expr::RuntimeData(LiteralData::Bool(comparison_result)));
                        }
                        _ => {
                            let msg = format!(
                                "Operator {op:?} not supported for structs. Only = and <> are allowed."
                            );
                            error = Some(RuntimeError::new(&msg, None, None));
                        }
                    }
                }
                // Handle list concatenation with +
                (
                    Expr::RuntimeList {
                        data_type: dt1,
                        data: data1,
                    },
                    Expr::RuntimeList {
                        data_type: _dt2,
                        data: data2,
                    },
                ) if matches!(op, Operator::Add) => {
                    let mut new_data = Vec::with_capacity(data1.len() + data2.len());
                    new_data.extend(data1.iter().cloned());
                    new_data.extend(data2.iter().cloned());
                    result = Ok(Expr::RuntimeList {
                        data_type: dt1.clone(),
                        data: new_data,
                    });
                }
                _ => {
                    let msg = format!(
                        "Expressions don't evaluate to anything applicable to a binary operator: {:?}, {:?}",
                        &left, &right
                    );
                    error = Some(RuntimeError::new(&msg, None, None));
                }
            }
        }
    }
    if let Some(e) = error {
        Err(e.into())
    } else {
        result
    }
}

// Helper function to recursively compare two expressions for equality
fn compare_exprs_for_equality(expr1: &Expr, expr2: &Expr) -> bool {
    match (expr1, expr2) {
        // Compare literals
        (
            Expr::Literal { value: l1, .. } | Expr::RuntimeData(l1),
            Expr::Literal { value: l2, .. } | Expr::RuntimeData(l2),
        ) => l1 == l2,

        // Compare structs recursively
        (
            Expr::RuntimeStruct {
                type_name: t1,
                fields: f1,
            },
            Expr::RuntimeStruct {
                type_name: t2,
                fields: f2,
            },
        ) => {
            t1 == t2
                && f1.len() == f2.len()
                && f1.iter().all(|(name, val1)| {
                    f2.get(name)
                        .is_some_and(|val2| compare_exprs_for_equality(val1, val2))
                })
        }

        // Compare lists
        (Expr::RuntimeList { data: d1, .. }, Expr::RuntimeList { data: d2, .. }) => {
            d1.len() == d2.len()
                && d1
                    .iter()
                    .zip(d2.iter())
                    .all(|(v1, v2)| compare_exprs_for_equality(v1, v2))
        }

        // Compare maps
        (Expr::RuntimeMap { data: d1, .. }, Expr::RuntimeMap { data: d2, .. }) => {
            d1.len() == d2.len()
                && d1.iter().all(|(k, v1)| {
                    d2.get(k)
                        .is_some_and(|v2| compare_exprs_for_equality(v1, v2))
                })
        }

        // Compare ranges
        (
            Expr::Range {
                start: start1,
                end: end1,
                ..
            },
            Expr::Range {
                start: start2,
                end: end2,
                ..
            },
        ) => start1 == start2 && end1 == end2,

        // Different types are not equal
        _ => false,
    }
}
