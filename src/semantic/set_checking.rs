//! Static integer-domain evaluation and conservative narrowing proofs.
use super::typecheck::Checker;
use super::CompileError;
use crate::sets::IntSet;
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr, LiteralData, Operator};

/// Evaluate a static domain without running user code. Type-domain references
/// are deliberately separate from runtime bindings; cycles are diagnosed.
pub(crate) fn domain(
    expr: &Expr,
    symbols: &SymbolTable,
    scope: usize,
    trail: &mut Vec<String>,
) -> Result<IntSet, CompileError> {
    let bad = || {
        CompileError::typecheck(
            "integer constraint requires a statically known integer set",
            expr.span(),
        )
    };
    match expr {
        Expr::BinaryExpr {
            left,
            op: Operator::Range,
            right,
            ..
        } => {
            let a = constant_int(left).ok_or_else(bad)?;
            let b = constant_int(right).ok_or_else(bad)?;
            Ok(IntSet::interval(a, b))
        }
        Expr::UnaryExpr {
            op: Operator::ToSet,
            expr,
            ..
        } => domain(expr, symbols, scope, trail),
        Expr::ListLiteral { data, .. } => {
            let mut result = IntSet::default();
            for e in data {
                let next = if let Some(n) = constant_int(e) {
                    IntSet::interval(n, n)
                } else {
                    domain(e, symbols, scope, trail)?
                };
                result = result.union(&next);
            }
            Ok(result)
        }
        Expr::BinaryExpr {
            left, op, right, ..
        } if matches!(
            op,
            Operator::Union | Operator::Intersection | Operator::Difference
        ) =>
        {
            let a = domain(left, symbols, scope, trail)?;
            let b = domain(right, symbols, scope, trail)?;
            Ok(match op {
                Operator::Union => a.union(&b),
                Operator::Intersection => a.intersection(&b),
                _ => a.difference(&b),
            })
        }
        Expr::Variable { name, .. } => {
            if trail.contains(name) {
                return Err(CompileError::typecheck(
                    "cyclic integer constraint",
                    expr.span(),
                ));
            }
            if let Some(index) = symbols.find_index_reachable_from(name, scope) {
                if let Some(Expr::Let {
                    value,
                    mutable: false,
                    ..
                }) = symbols.get_symbol_value(&index)
                {
                    trail.push(name.clone());
                    let result = domain(value, symbols, index.0, trail);
                    trail.pop();
                    return result;
                }
            }
            let (def_scope, ty) = symbols
                .lookup_type_with_scope(name, scope)
                .ok_or_else(bad)?;
            trail.push(name.clone());
            let result = match ty {
                DataType::IntConstraint(e) => domain(&e, symbols, def_scope, trail),
                DataType::IntSubset(s) => Ok(s),
                DataType::TypeRef(n) => domain(
                    &Expr::Variable {
                        name: n,
                        index: (0, 0),
                        span: expr.span(),
                    },
                    symbols,
                    def_scope,
                    trail,
                ),
                _ => Err(bad()),
            };
            trail.pop();
            result
        }
        _ => Err(bad()),
    }
}

fn constant_int(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Literal {
            value: LiteralData::Int(n),
            ..
        } => Some(*n),
        Expr::BinaryExpr {
            left, op, right, ..
        } => {
            let (a, b) = (constant_int(left)?, constant_int(right)?);
            Some(match op {
                Operator::Add => a.wrapping_add(b),
                Operator::Sub => a.wrapping_sub(b),
                Operator::Mul => a.wrapping_mul(b),
                Operator::Div if b != 0 => a.wrapping_div(b),
                _ => return None,
            })
        }
        _ => None,
    }
}

impl Checker<'_> {
    pub(crate) fn membership_refinement(
        &self,
        cond: &Expr,
        scope: usize,
        positive: bool,
    ) -> Option<((usize, usize), IntSet)> {
        let Expr::BinaryExpr {
            left, op, right, ..
        } = cond
        else {
            return None;
        };
        if !matches!(op, Operator::In | Operator::NotIn) {
            return None;
        }
        let Expr::Variable { name, index, span } = &**left else {
            return None;
        };
        if self.symbols().is_mutable(index) {
            return None;
        }
        let ty = self.symbol_type(index, name, *span).ok()?;
        let universe = match self.resolve(&ty, scope, *span).ok()? {
            DataType::Int => IntSet::interval(i64::MIN, i64::MAX),
            DataType::IntSubset(s) => s,
            _ => return None,
        };
        let inside = positive != matches!(op, Operator::NotIn);
        let exact = domain(right, self.symbols(), scope, &mut Vec::new()).ok();
        let domain = if let Some(s) = exact {
            s
        } else if inside {
            let Expr::Variable { name, index, span } = &**right else {
                return None;
            };
            let ty = self.symbol_type(index, name, *span).ok()?;
            match self.resolve(&ty, scope, *span).ok()? {
                DataType::Set { element_type } | DataType::List { element_type } => {
                    match *element_type {
                        DataType::IntSubset(s) => s,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        } else {
            return None;
        };
        Some((
            *index,
            if inside {
                universe.intersection(&domain)
            } else {
                universe.difference(&domain)
            },
        ))
    }

    pub(crate) fn refined_branch(
        &mut self,
        expr: &mut Expr,
        cond: &Expr,
        scope: usize,
        positive: bool,
    ) -> Result<DataType, CompileError> {
        let depth = self.refinements.len();
        if let Some(proof) = self.membership_refinement(cond, scope, positive) {
            self.refinements.push(proof);
        }
        let result = self.check(expr, scope);
        self.refinements.truncate(depth);
        result
    }
    /// Check an assignment boundary using expression evidence, including
    /// immutable integer bindings. Never use a mutable initializer as proof.
    pub(crate) fn compatible_value(
        &self,
        expected: &DataType,
        actual: &DataType,
        scope: usize,
        expr: &Expr,
        context: &str,
    ) -> Result<(), CompileError> {
        let at = super::typecheck::result_span(expr);
        if self
            .compatible(expected, actual, scope, at, context)
            .is_ok()
        {
            return Ok(());
        }
        let expected_resolved = self.resolve(expected, scope, expr.span())?;
        if expected_resolved == erase_constraints(expected_resolved.clone()) {
            return self.compatible(expected, actual, scope, at, context);
        }
        if let DataType::Set { element_type } = &expected_resolved {
            if let DataType::IntSubset(required) = &**element_type {
                if matches!(
                    self.resolve(actual, scope, expr.span())?,
                    DataType::Set { .. }
                ) {
                    if let Ok(values) = domain(expr, self.symbols(), scope, &mut Vec::new()) {
                        if values.is_subset(required) {
                            return Ok(());
                        }
                        return Err(CompileError::typecheck(
                            &format!("{context}: set contains members outside {expected}"),
                            expr.span(),
                        ));
                    }
                }
            }
        }
        if let Expr::Block {
            body, environment, ..
        }
        | Expr::Program {
            body, environment, ..
        } = expr
        {
            if let Some(tail) = body.last() {
                return self.compatible_value(expected, actual, *environment, tail, context);
            }
        }
        if let DataType::IntSubset(required) = &expected_resolved {
            if let Some(possible) = self.possible_ints(expr, actual, scope, 0) {
                if possible.is_subset(required) {
                    return Ok(());
                }
                return Err(CompileError::typecheck(&format!("{context}: value may be outside {expected} ({required}); possible values: {possible}"), expr.span()));
            }
            return Err(CompileError::typecheck(&format!("{context}: cannot prove that {actual} is within {expected} ({required}); runtime narrowing checks are not supported"), expr.span()));
        }
        // Collection literals can prove each member separately. Existing
        // collection values require subtype compatibility of their types.
        match (&expected_resolved, expr) {
            (
                DataType::List { element_type },
                Expr::ListLiteral {
                    data, data_type, ..
                },
            ) => {
                for e in data {
                    self.compatible_value(element_type, data_type, scope, e, context)?;
                }
                return Ok(());
            }
            (
                DataType::Set { element_type },
                Expr::UnaryExpr {
                    op: Operator::ToSet,
                    expr: inner,
                    ..
                },
            ) => {
                if let DataType::IntSubset(required) = &**element_type {
                    if let Ok(values) = domain(inner, self.symbols(), scope, &mut Vec::new()) {
                        if values.is_subset(required) {
                            return Ok(());
                        }
                    }
                }
            }
            (
                DataType::Map {
                    key_type,
                    value_type,
                },
                Expr::MapLiteral {
                    key_type: actual_key,
                    value_type: actual_value,
                    data,
                    ..
                },
            ) => {
                for (key, e) in data {
                    let key_expr = Expr::Literal {
                        value: LiteralData::from(key.clone()),
                        span: expr.span(),
                    };
                    self.compatible_value(key_type, actual_key, scope, &key_expr, context)?;
                    self.compatible_value(value_type, actual_value, scope, e, context)?;
                }
                return Ok(());
            }
            _ => {}
        }
        self.compatible(expected, actual, scope, at, context)
    }

    pub(crate) fn possible_ints(
        &self,
        expr: &Expr,
        actual: &DataType,
        scope: usize,
        depth: usize,
    ) -> Option<IntSet> {
        if depth > 64 {
            return None;
        }
        if let Some(n) = constant_int(expr) {
            return Some(IntSet::interval(n, n));
        }
        if let Ok(DataType::IntSubset(s)) = self.resolve(actual, scope, expr.span()) {
            return Some(s);
        }
        match expr {
            Expr::Variable { index, .. } if !self.symbols().is_mutable(index) => {
                if let Some(Expr::Let {
                    value, data_type, ..
                }) = self.symbols().get_symbol_value(index)
                {
                    self.possible_ints(value, data_type, index.0, depth + 1)
                } else {
                    None
                }
            }
            Expr::Block {
                body, environment, ..
            }
            | Expr::Program {
                body, environment, ..
            } => self.possible_ints(body.last()?, actual, *environment, depth + 1),
            Expr::If {
                then, final_else, ..
            } => Some(
                self.possible_ints(then, actual, scope, depth + 1)?
                    .union(&self.possible_ints(final_else, actual, scope, depth + 1)?),
            ),
            Expr::BinaryExpr {
                left, op, right, ..
            } if matches!(op, Operator::Add | Operator::Sub | Operator::Mul) => {
                let infer = |e: &Expr| {
                    let ty = match e {
                        Expr::Variable { index, .. } => self
                            .symbols()
                            .get_symbol_type(index)
                            .unwrap_or(DataType::Int),
                        _ => DataType::Int,
                    };
                    self.possible_ints(e, &ty, scope, depth + 1)
                };
                let a = infer(left)?;
                let b = infer(right)?;
                let mut result = IntSet::default();
                for &(lo, hi) in &a.0 {
                    for &(l, h) in &b.0 {
                        let vals: Vec<i128> = [lo, hi]
                            .into_iter()
                            .flat_map(|x| {
                                [l, h].into_iter().map(move |y| match op {
                                    Operator::Add => x as i128 + y as i128,
                                    Operator::Sub => x as i128 - y as i128,
                                    _ => x as i128 * y as i128,
                                })
                            })
                            .collect();
                        let min = i64::try_from(*vals.iter().min()?).ok()?;
                        let max = i64::try_from(*vals.iter().max()?).ok()?;
                        result = result.union(&IntSet::interval(min, max));
                    }
                }
                Some(result)
            }
            _ => None,
        }
    }
}

pub(crate) fn integer_join(a: &DataType, b: &DataType) -> Option<DataType> {
    match (a, b) {
        (DataType::IntSubset(a), DataType::IntSubset(b)) => Some(DataType::IntSubset(a.union(b))),
        (DataType::Int, DataType::IntSubset(_)) | (DataType::IntSubset(_), DataType::Int) => {
            Some(DataType::Int)
        }
        (DataType::List { element_type: a }, DataType::List { element_type: b }) => {
            integer_join(a, b).map(|t| DataType::List {
                element_type: Box::new(t),
            })
        }
        (DataType::Set { element_type: a }, DataType::Set { element_type: b }) => {
            integer_join(a, b).map(|t| DataType::Set {
                element_type: Box::new(t),
            })
        }
        _ => None,
    }
}

pub(crate) fn domain_expression(set: &IntSet, span: crate::syntax::Span) -> Expr {
    let mut expr = Expr::UnaryExpr {
        op: Operator::ToSet,
        expr: Box::new(Expr::ListLiteral {
            data: vec![],
            data_type: DataType::Int,
            span,
        }),
        span,
    };
    for &(lo, hi) in &set.0 {
        let range = Expr::BinaryExpr {
            left: Box::new(Expr::Literal {
                value: LiteralData::Int(lo),
                span,
            }),
            op: Operator::Range,
            right: Box::new(Expr::Literal {
                value: LiteralData::Int(hi),
                span,
            }),
            span,
        };
        expr = Expr::BinaryExpr {
            left: Box::new(expr),
            op: Operator::Union,
            right: Box::new(range),
            span,
        };
    }
    expr
}

/// Backend representation, after all constraints have been verified.
pub fn erase_constraints(ty: DataType) -> DataType {
    match ty {
        DataType::IntSubset(_) => DataType::Int,
        DataType::List { element_type } => DataType::List {
            element_type: Box::new(erase_constraints(*element_type)),
        },
        DataType::Set { element_type } => DataType::Set {
            element_type: Box::new(erase_constraints(*element_type)),
        },
        DataType::Map {
            key_type,
            value_type,
        } => DataType::Map {
            key_type: Box::new(erase_constraints(*key_type)),
            value_type: Box::new(erase_constraints(*value_type)),
        },
        DataType::Fn {
            params,
            return_type,
        } => DataType::Fn {
            params: params
                .into_iter()
                .map(|p| crate::syntax::FnTypeParam {
                    name: p.name,
                    data_type: erase_constraints(p.data_type),
                    span: p.span,
                })
                .collect(),
            return_type: Box::new(erase_constraints(*return_type)),
        },
        other => other,
    }
}
