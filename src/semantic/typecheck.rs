// Type Checking Module
//
// `typecheck` is the dispatcher: it matches on the expression and hands each
// family of nodes to the module that owns its typing rules —
// `typecheck_collections`, `typecheck_control`, `typecheck_expr`,
// `typecheck_functions`, `typecheck_structs`.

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
    _current_scope_id: usize,
) -> Result<DataType, CompileError> {
    match expr {
        Expr::Literal(l) | Expr::RuntimeData(l) => Ok(typecheck_expr::literal(l)),

        Expr::BinaryExpr { left, op, right } => {
            typecheck_expr::binary_expr(left, op, right, symbols, _current_scope_id)
        }

        Expr::UnaryExpr { op, expr } => {
            typecheck_expr::unary_expr(op, expr, symbols, _current_scope_id)
        }

        Expr::If {
            cond,
            then,
            final_else,
        } => typecheck_control::if_expr(cond, then, final_else, symbols, _current_scope_id),

        Expr::While { cond, body } => {
            typecheck_control::while_expr(cond, body, symbols, _current_scope_id)
        }

        Expr::Variable { name, index, span } => {
            typecheck_expr::variable(name, index, span, symbols)
        }

        Expr::Let {
            var_name,
            value,
            data_type,
            index: _,
            mutable: _,
            span,
        } => typecheck_expr::let_expr(var_name, value, data_type, span, symbols, _current_scope_id),

        Expr::Assign {
            name,
            value,
            index,
            span,
        } => typecheck_expr::assign(name, value, index, span, symbols, _current_scope_id),

        Expr::FieldAssign {
            expr,
            field_name,
            value,
            index,
        } => typecheck_structs::field_assign(
            expr,
            field_name,
            value,
            index,
            symbols,
            _current_scope_id,
        ),

        Expr::ListLiteral { data_type, data } => {
            typecheck_collections::list_literal(data_type, data, symbols, _current_scope_id)
        }

        Expr::RuntimeList { data_type, data: _ } => typecheck_collections::runtime_list(data_type),

        Expr::MapLiteral {
            key_type,
            value_type,
            data,
        } => typecheck_collections::map_literal(
            key_type,
            value_type,
            data,
            symbols,
            _current_scope_id,
        ),

        Expr::RuntimeMap {
            key_type,
            value_type,
            ..
        } => typecheck_collections::runtime_map(key_type, value_type),

        Expr::Range(start, end) => typecheck_collections::range(start, end),

        Expr::Call {
            fn_name,
            index,
            args,
            span,
        } => typecheck_functions::call(fn_name, index, args, span, symbols, _current_scope_id),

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
            span,
            symbols,
            _current_scope_id,
        ),

        Expr::Lambda { value: func, .. } => {
            typecheck_functions::lambda(func, symbols, _current_scope_id)
        }

        Expr::DefineFunction { value, .. } => {
            typecheck_functions::define_function(value, symbols, _current_scope_id)
        }

        Expr::DefineType { .. } => typecheck_structs::define_type(),

        Expr::Block { body, environment } => typecheck_control::block(body, *environment, symbols),

        Expr::Program { body, environment } => {
            typecheck_control::program(body, *environment, symbols)
        }

        Expr::Output { data } => typecheck_expr::output(data, symbols, _current_scope_id),

        Expr::Return(expr) => typecheck_control::return_expr(expr, symbols, _current_scope_id),

        Expr::Match { .. } => typecheck_control::match_expr(),

        Expr::Unit => Ok(DataType::Unsolved), // Unit type could be a specific type in the future

        Expr::Len { expr } => typecheck_expr::len(expr, symbols, _current_scope_id),

        Expr::Index { expr, index, .. } => {
            typecheck_expr::index(expr, index, symbols, _current_scope_id)
        }

        Expr::StructLiteral { type_name, fields } => {
            typecheck_structs::struct_literal(type_name, fields, symbols, _current_scope_id)
        }

        Expr::RuntimeStruct { type_name, .. } => typecheck_structs::runtime_struct(type_name),

        Expr::FieldAccess { expr, field_name } => {
            typecheck_structs::field_access(expr, field_name, symbols, _current_scope_id)
        }
    }
}
