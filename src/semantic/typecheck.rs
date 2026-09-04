// Type Checking Module
//
// `typecheck` is the dispatcher: it matches on the expression and hands each
// family of nodes to the module that owns its typing rules —
// `typecheck_collections`, `typecheck_control`, `typecheck_expr`,
// `typecheck_functions`, `typecheck_structs`.
//
// Every node carries the source `Span` it was parsed from (see `Expr::span`),
// and the dispatcher passes it along so each rule reports errors at the node
// that violated it — or at the offending sub-expression, when that is more
// precise (an argument, a list element, a condition).

use crate::semantic::CompileError;
use crate::semantic::{
    typecheck_collections, typecheck_control, typecheck_expr, typecheck_functions,
    typecheck_structs,
};
use crate::symboltable::SymbolTable;
use crate::syntax::{DataType, Expr};

/// Verbose tracing for the whole type-checking pass; read by the submodules too.
pub(crate) const DEBUG: bool = false;

/// Determine the type of `expr`, or report why it can't be typed.
///
/// This is purely a dispatcher — every rule lives in one of the sibling
/// `typecheck_*` modules. Nodes recurse back through here, so a submodule never
/// needs to know about any other.
pub fn typecheck(
    expr: &Expr,
    symbols: &SymbolTable,
    scope: usize,
) -> Result<DataType, CompileError> {
    match expr {
        Expr::Literal { value, .. } | Expr::RuntimeData(value) => {
            Ok(typecheck_expr::literal(value))
        }

        Expr::BinaryExpr {
            left,
            op,
            right,
            span,
        } => typecheck_expr::binary_expr(left, op, right, *span, symbols, scope),

        Expr::UnaryExpr { op, expr, span } => {
            typecheck_expr::unary_expr(op, expr, *span, symbols, scope)
        }

        Expr::If {
            cond,
            then,
            final_else,
            span,
        } => typecheck_control::if_expr(cond, then, final_else, *span, symbols, scope),

        Expr::While { cond, body, .. } => typecheck_control::while_expr(cond, body, symbols, scope),

        Expr::Variable { name, index, span } => {
            typecheck_expr::variable(name, index, *span, symbols)
        }

        Expr::Let {
            var_name,
            value,
            data_type,
            span,
            ..
        } => typecheck_expr::let_expr(var_name, value, data_type, *span, symbols, scope),

        Expr::Assign {
            name,
            value,
            index,
            span,
        } => typecheck_expr::assign(name, value, index, *span, symbols, scope),

        Expr::FieldAssign {
            expr,
            field_name,
            value,
            index,
            span,
        } => typecheck_structs::field_assign(expr, field_name, value, index, *span, symbols, scope),

        Expr::ListLiteral {
            data_type,
            data,
            span,
        } => typecheck_collections::list_literal(data_type, data, *span, symbols, scope),

        Expr::RuntimeList { data_type, .. } => typecheck_collections::runtime_list(data_type),

        Expr::MapLiteral {
            key_type,
            value_type,
            data,
            span,
        } => typecheck_collections::map_literal(key_type, value_type, data, *span, symbols, scope),

        Expr::RuntimeMap {
            key_type,
            value_type,
            ..
        } => typecheck_collections::runtime_map(key_type, value_type),

        Expr::Range { start, end, span } => typecheck_collections::range(start, end, *span),

        Expr::Call {
            fn_name,
            index,
            args,
            span,
        } => typecheck_functions::call(fn_name, index, args, *span, symbols, scope),

        Expr::MethodCall {
            receiver,
            method_name,
            fn_index,
            args,
            span,
        } => typecheck_functions::method_call(
            receiver,
            method_name,
            fn_index,
            args,
            *span,
            symbols,
            scope,
        ),

        Expr::Lambda { value: func, .. } => typecheck_functions::lambda(func, symbols, scope),

        Expr::DefineFunction { value, .. } => {
            typecheck_functions::define_function(value, symbols, scope)
        }

        Expr::DefineType { .. } => typecheck_structs::define_type(),

        Expr::Block {
            body, environment, ..
        } => typecheck_control::block(body, *environment, symbols),

        Expr::Program {
            body, environment, ..
        } => typecheck_control::program(body, *environment, symbols),

        Expr::Output { data, .. } => typecheck_expr::output(data, symbols, scope),

        Expr::Return { expr, .. } => typecheck_control::return_expr(expr, symbols, scope),

        Expr::Match { .. } => typecheck_control::match_expr(),

        Expr::Unit => Ok(DataType::Unsolved), // Unit type could be a specific type in the future

        Expr::Len { expr, .. } => typecheck_expr::len(expr, symbols, scope),

        Expr::Index { expr, index, .. } => typecheck_expr::index(expr, index, symbols, scope),

        Expr::StructLiteral {
            type_name,
            fields,
            span,
        } => typecheck_structs::struct_literal(type_name, fields, *span, symbols, scope),

        Expr::RuntimeStruct { type_name, .. } => typecheck_structs::runtime_struct(type_name),

        Expr::FieldAccess {
            expr,
            field_name,
            span,
        } => typecheck_structs::field_access(expr, field_name, *span, symbols, scope),
    }
}
