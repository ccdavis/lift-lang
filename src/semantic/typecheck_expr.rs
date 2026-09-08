//! Core expression rules: operators, variable references, `let`, assignment,
//! `output`, `len` and indexing.
//!
//! `Int` and `Flt` mix only here, inside arithmetic and comparison operators
//! (the result is `Flt`); at every other boundary they are distinct types.

use super::typecheck::Checker;
use super::{op_symbol, types_compatible, CompileError};
use crate::syntax::{DataType, Expr, Operator, Span};

fn is_numeric(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Int | DataType::IntSubset(_) | DataType::Flt
    )
}

impl Checker<'_> {
    /// Binary operators: arithmetic needs numeric operands (`+` also
    /// concatenates strings); ordering needs numeric operands; equality
    /// needs two values of one type; `and`/`or` need booleans; `..` needs
    /// integers. `Unit` is never an operand.
    pub(crate) fn binary_expr(
        &mut self,
        left: &mut Expr,
        op: &Operator,
        right: &mut Expr,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let left_type = self.check(left, scope)?;
        let right_type = self.check(right, scope)?;
        let lhs =
            super::set_checking::erase_constraints(self.resolve(&left_type, scope, left.span())?);
        let rhs = super::set_checking::erase_constraints(self.resolve(
            &right_type,
            scope,
            right.span(),
        )?);

        let symbol = op_symbol(op);
        for (operand, resolved) in [(&*left, &lhs), (&*right, &rhs)] {
            if matches!(resolved, DataType::Unit) {
                return Err(CompileError::typecheck(
                    &format!("cannot apply `{symbol}` to a value of type Unit"),
                    operand.span(),
                ));
            }
        }

        match op {
            Operator::Union | Operator::Intersection | Operator::Difference | Operator::Subset => {
                let member = |t: &DataType| match t {
                    DataType::Range => Some(DataType::Int),
                    DataType::Set { element_type } | DataType::List { element_type } if matches!(&**element_type, DataType::Int | DataType::Str | DataType::Bool) => Some(*element_type.clone()),
                    _ => None,
                };
                match (member(&lhs), member(&rhs)) {
                    (Some(a), Some(b)) if a == b => Ok(if matches!(op, Operator::Subset) { DataType::Bool } else { DataType::Set { element_type: Box::new(a) } }),
                    _ => Err(CompileError::typecheck("set algebra requires sets or ranges with the same base member type", span)),
                }
            }
            Operator::In | Operator::NotIn => {
                let member = match &rhs {
                    DataType::Range => DataType::Int,
                    DataType::Set { element_type } | DataType::List { element_type } => *element_type.clone(),
                    DataType::Map { key_type, .. } => *key_type.clone(),
                    _ => return Err(CompileError::typecheck("membership requires a set, range, list or map", right.span())),
                };
                if types_compatible(&member, &lhs) { Ok(DataType::Bool) } else { Err(CompileError::typecheck(&format!("membership requires {member}, got {left_type}"), left.span())) }
            }
            Operator::Add | Operator::Sub | Operator::Mul | Operator::Div => match (&lhs, &rhs) {
                (DataType::Int, DataType::Int) => Ok(DataType::Int),
                (DataType::Flt, DataType::Flt)
                | (DataType::Int, DataType::Flt)
                | (DataType::Flt, DataType::Int) => Ok(DataType::Flt),
                (DataType::Str, DataType::Str) if matches!(op, Operator::Add) => Ok(DataType::Str),
                _ => Err(CompileError::typecheck(
                    &format!(
                        "type mismatch in binary operation `{symbol}`: {left_type} and {right_type}"
                    ),
                    span,
                )),
            },
            Operator::Gt | Operator::Lt | Operator::Gte | Operator::Lte => {
                if is_numeric(&lhs) && is_numeric(&rhs) {
                    Ok(DataType::Bool)
                } else {
                    Err(CompileError::typecheck(
                        &format!(
                            "Cannot compare {left_type} and {right_type} with `{symbol}`; \
                             ordering is defined for Int and Flt only"
                        ),
                        span,
                    ))
                }
            }
            Operator::Eq | Operator::Neq => {
                let integer_set = |t: &DataType| matches!(t, DataType::Range) || matches!(t, DataType::Set { element_type } if matches!(&**element_type, DataType::Int));
                if integer_set(&lhs) && integer_set(&rhs) { return Ok(DataType::Bool); }
                if types_compatible(&lhs, &rhs) || (is_numeric(&lhs) && is_numeric(&rhs)) {
                    Ok(DataType::Bool)
                } else {
                    Err(CompileError::typecheck(
                        &format!("Cannot compare {left_type} and {right_type} for equality"),
                        span,
                    ))
                }
            }
            Operator::And | Operator::Or => match (&lhs, &rhs) {
                (DataType::Bool, DataType::Bool) => Ok(DataType::Bool),
                _ => Err(CompileError::typecheck(
                    &format!(
                        "Logical operators require boolean operands, got {left_type} and {right_type}"
                    ),
                    span,
                )),
            },
            Operator::Range => match (&lhs, &rhs) {
                (DataType::Int, DataType::Int) => Ok(DataType::Range),
                _ => Err(CompileError::typecheck(
                    &format!(
                        "Range operator '..' requires integer operands: {left_type} .. {right_type}"
                    ),
                    span,
                )),
            },
            Operator::Not | Operator::ToSet => Err(CompileError::internal(
                "`not` used as a binary operator",
                span,
            )),
        }
    }

    /// The only unary operator is `not`, which requires a boolean.
    pub(crate) fn unary_expr(
        &mut self,
        op: &Operator,
        expr: &mut Expr,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let expr_type = self.check(expr, scope)?;
        let resolved = self.resolve(&expr_type, scope, expr.span())?;
        match op {
            Operator::ToSet => {
                let element_type = match resolved {
                    DataType::Range => DataType::Int,
                    DataType::Set { element_type } | DataType::List { element_type } => {
                        *element_type
                    }
                    _ => {
                        return Err(CompileError::typecheck(
                            "set requires a list, range or set",
                            span,
                        ))
                    }
                };
                let base = super::set_checking::erase_constraints(self.resolve(
                    &element_type,
                    scope,
                    span,
                )?);
                if !matches!(base, DataType::Int | DataType::Str | DataType::Bool) {
                    return Err(CompileError::typecheck("set members currently require Int, Str or Bool; compound member equality is not yet supported", span));
                }
                Ok(DataType::Set {
                    element_type: Box::new(element_type),
                })
            }
            Operator::Not => match resolved {
                DataType::Bool => Ok(DataType::Bool),
                _ => Err(CompileError::typecheck(
                    &format!("Not operator requires boolean operand, got {expr_type}"),
                    span,
                )),
            },
            _ => Err(CompileError::internal(
                &format!("`{}` used as a unary operator", op_symbol(op)),
                span,
            )),
        }
    }

    /// A variable reference: bound to the nearest declaration, checked
    /// against the closure rule, typed from the symbol table.
    pub(crate) fn variable(
        &mut self,
        name: &str,
        index: &mut (usize, usize),
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        if self.is_resolving() {
            *index = self
                .symbols()
                .find_index_reachable_from(name, scope)
                .ok_or_else(|| {
                    CompileError::name(
                        &format!("use of undeclared or not yet declared variable '{name}'"),
                        span,
                    )
                })?;
        }
        self.check_capture(index, name, span)?;
        self.symbol_type(index, name, span)
    }

    /// Declare variable `name` in `scope` with the given (possibly still
    /// unresolved) type. A symbol without a type is poisoned: later uses of
    /// it are silent errors, since its definition has already been reported.
    #[allow(clippy::too_many_arguments)]
    fn declare_variable(
        &mut self,
        name: &str,
        data_type: DataType,
        value: &Expr,
        index: &mut (usize, usize),
        mutable: bool,
        span: Span,
        scope: usize,
    ) -> Result<(), CompileError> {
        let Some(symbols) = self.symbols_mut() else {
            return Ok(());
        };
        let poisoned = matches!(data_type, DataType::Unsolved);
        let symbol = Expr::Let {
            var_name: name.to_string(),
            data_type: data_type.clone(),
            value: Box::new(value.clone()),
            index: (0, 0),
            mutable,
            span,
        };
        let slot = symbols
            .add_symbol(name, symbol, scope)
            .map_err(|e| e.or_span(span))?;
        *index = (scope, slot);
        symbols.set_symbol_type(index, data_type);
        if poisoned {
            self.poison(*index);
        }
        Ok(())
    }

    /// `let x = v` / `let x: T = v` — with an annotation the value must be
    /// compatible with it and the variable has type `T` (an alias stays an
    /// alias); without one the variable has the value's type. The type is
    /// written into the symbol table and the node. A `let` has no value.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn let_expr(
        &mut self,
        var_name: &str,
        data_type: &mut DataType,
        value: &mut Expr,
        index: &mut (usize, usize),
        mutable: bool,
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let declared = data_type.clone();
        let annotated = !matches!(declared, DataType::Unsolved);

        // Whatever happens below, the variable must exist afterwards so later
        // statements that use it are not reported as well.
        macro_rules! fail {
            ($err:expr) => {{
                let err = $err;
                let fallback = if annotated {
                    declared.clone()
                } else {
                    DataType::Unsolved
                };
                self.declare_variable(var_name, fallback, value, index, mutable, span, scope)?;
                return Err(err);
            }};
        }

        let annotation = if annotated {
            match self.resolve(&declared, scope, span) {
                Ok(resolved) => Some(resolved),
                Err(err) => fail!(err),
            }
        } else {
            None
        };

        // An empty collection literal has no element to infer from: it takes
        // its types from the annotation, and needs one.
        match (value.is_empty_collection(), &annotation) {
            (Some(kind), None) => fail!(CompileError::typecheck(
                &format!(
                    "Cannot infer type for '{var_name}': an empty {kind} needs a type annotation"
                ),
                value.span(),
            )),
            (Some(kind), Some(annotation))
                if self.is_resolving() && !value.seed_empty_collection(annotation) =>
            {
                fail!(CompileError::typecheck(
                    &format!(
                        "type annotation mismatch for '{var_name}': \
                         expected {declared}, got an empty {kind}"
                    ),
                    value.span(),
                ))
            }
            _ => {}
        }

        let value_type = match self.check(value, scope) {
            Ok(value_type) => value_type,
            Err(err) => fail!(err),
        };
        if matches!(value_type, DataType::Unit) {
            fail!(CompileError::typecheck(
                &format!("cannot bind a value of type Unit to '{var_name}'"),
                value.span(),
            ));
        }

        let recorded = if annotated {
            if let Err(err) = self.compatible_value(
                &declared,
                &value_type,
                scope,
                value,
                &format!("type annotation mismatch for '{var_name}'"),
            ) {
                fail!(err);
            }
            declared
        } else {
            value_type
        };

        if self.is_resolving() {
            *data_type = recorded.clone();
        }
        self.declare_variable(var_name, recorded, value, index, mutable, span, scope)?;
        Ok(DataType::Unit)
    }

    /// `x := v` — the target must be a mutable binding that is not captured
    /// by a closure, and the value must be compatible with its type. Has no
    /// value.
    pub(crate) fn assign(
        &mut self,
        name: &str,
        value: &mut Expr,
        index: &mut (usize, usize),
        span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        if self.is_resolving() {
            *index = self
                .symbols()
                .find_index_reachable_from(name, scope)
                .ok_or_else(|| {
                    CompileError::name(
                        &format!("Cannot assign to undeclared variable '{name}'"),
                        span,
                    )
                })?;
        }
        if !self.symbols().is_mutable(index) {
            return Err(CompileError::typecheck(
                &format!(
                    "Cannot assign to immutable variable '{name}'. \
                     Use 'let var' to declare mutable variables."
                ),
                span,
            ));
        }
        self.check_capture(index, name, span)?;
        let var_type = self.symbol_type(index, name, span)?;

        let value_type = self.check(value, scope)?;
        if matches!(value_type, DataType::Unit) {
            return Err(CompileError::typecheck(
                &format!("cannot assign a value of type Unit to '{name}'"),
                value.span(),
            ));
        }
        self.compatible_value(
            &var_type,
            &value_type,
            scope,
            value,
            &format!("cannot assign to '{name}'"),
        )?;
        Ok(DataType::Unit)
    }

    /// `output(a, b)` — every argument must have a value; produces none.
    pub(crate) fn output(
        &mut self,
        data: &mut [Expr],
        scope: usize,
    ) -> Result<DataType, CompileError> {
        for expr in data.iter_mut() {
            let data_type = self.check(expr, scope)?;
            if matches!(data_type, DataType::Unit) {
                return Err(CompileError::typecheck(
                    "cannot output a value of type Unit",
                    expr.span(),
                ));
            }
        }
        Ok(DataType::Unit)
    }

    /// `len(x)` — defined for strings, lists and maps; always `Int`.
    pub(crate) fn len(&mut self, expr: &mut Expr, scope: usize) -> Result<DataType, CompileError> {
        let expr_type = self.check(expr, scope)?;
        match self.resolve(&expr_type, scope, expr.span())? {
            DataType::Str
            | DataType::List { .. }
            | DataType::Map { .. }
            | DataType::Set { .. }
            | DataType::Range => Ok(DataType::Int),
            _ => Err(CompileError::typecheck(
                &format!("len() requires Str, List, or Map argument, found {expr_type}"),
                expr.span(),
            )),
        }
    }

    /// `xs[i]` — a list indexed by `Int` yields its element type; a map
    /// indexed by its key type yields its value type.
    pub(crate) fn index(
        &mut self,
        expr: &mut Expr,
        index: &mut Expr,
        _span: Span,
        scope: usize,
    ) -> Result<DataType, CompileError> {
        let expr_type = self.check(expr, scope)?;
        let index_type = self.check(index, scope)?;
        match self.resolve(&expr_type, scope, expr.span())? {
            DataType::List { element_type } => {
                self.compatible(
                    &DataType::Int,
                    &index_type,
                    scope,
                    index.span(),
                    "List index must be of type Int",
                )?;
                Ok(*element_type)
            }
            DataType::Map {
                key_type,
                value_type,
            } => {
                self.compatible(
                    &key_type,
                    &index_type,
                    scope,
                    index.span(),
                    &format!("Map key must be of type {key_type}"),
                )?;
                Ok(*value_type)
            }
            _ => Err(CompileError::typecheck(
                &format!(
                    "Cannot index into type {expr_type}, only List and Map types can be indexed"
                ),
                expr.span(),
            )),
        }
    }
}

impl Expr {
    /// `Some("list")` / `Some("map")` for an empty collection literal.
    fn is_empty_collection(&self) -> Option<&'static str> {
        match self {
            Expr::UnaryExpr {
                op: Operator::ToSet,
                expr,
                ..
            } if expr.is_empty_collection() == Some("list") => Some("set"),
            Expr::ListLiteral { data, .. } if data.is_empty() => Some("list"),
            Expr::MapLiteral { data, .. } if data.is_empty() => Some("map"),
            _ => None,
        }
    }

    /// Give an empty collection literal the element types of `annotation`.
    /// Returns `false` if the annotation is not a collection of that kind.
    fn seed_empty_collection(&mut self, annotation: &DataType) -> bool {
        match (self, annotation) {
            (
                Expr::UnaryExpr {
                    op: Operator::ToSet,
                    expr,
                    ..
                },
                DataType::Set { element_type },
            ) => expr.seed_empty_collection(&DataType::List {
                element_type: element_type.clone(),
            }),
            (Expr::ListLiteral { data_type, .. }, DataType::List { element_type }) => {
                *data_type = (**element_type).clone();
                true
            }
            (
                Expr::MapLiteral {
                    key_type,
                    value_type,
                    ..
                },
                DataType::Map {
                    key_type: k,
                    value_type: v,
                },
            ) => {
                *key_type = (**k).clone();
                *value_type = (**v).clone();
                true
            }
            _ => false,
        }
    }
}
