//! Shared codegen types: how a resolved Lift type maps to a Cranelift value
//! type and to the runtime's type tag, what the generator knows about a
//! variable slot, and the [`Operand`] every expression compiles to.

use crate::compile_types::is_heap_type;
use crate::syntax::DataType;
use cranelift::prelude::*;
use cranelift_codegen::ir::StackSlot;

/// Whether the holder of a heap value owns one reference to it. See the
/// ownership invariant at the top of `codegen.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ownership {
    /// The holder has a +1 reference it must release or hand over.
    Owned,
    /// The reference belongs to a variable, parameter or capture slot.
    Borrowed,
}

/// What compiling an expression yields: the Cranelift value (none for
/// `Unit`), its resolved Lift type, and who owns it if it is a heap value.
#[derive(Clone, Debug)]
pub(super) struct Operand {
    pub value: Option<Value>,
    pub ty: DataType,
    pub ownership: Ownership,
}

impl Operand {
    pub fn unit() -> Self {
        Self {
            value: None,
            ty: DataType::Unit,
            ownership: Ownership::Borrowed,
        }
    }

    pub fn owned(value: Value, ty: DataType) -> Self {
        Self {
            value: Some(value),
            ty,
            ownership: Ownership::Owned,
        }
    }

    pub fn borrowed(value: Value, ty: DataType) -> Self {
        Self {
            value: Some(value),
            ty,
            ownership: Ownership::Borrowed,
        }
    }

    /// A heap value the holder must release or hand over.
    pub fn is_owned_heap(&self) -> bool {
        self.value.is_some() && self.ownership == Ownership::Owned && is_heap_type(&self.ty)
    }

    /// A heap value that belongs to a slot; retain it to keep it.
    pub fn is_borrowed_heap(&self) -> bool {
        self.value.is_some() && self.ownership == Ownership::Borrowed && is_heap_type(&self.ty)
    }
}

/// A variable's stack slot. Slots are keyed by symbol index, so a shadowing
/// `let` in a nested block and a variable whose type differs between scopes
/// each get their own.
#[derive(Clone, Debug)]
pub(super) struct VarInfo {
    pub slot: StackSlot,
    /// Resolved Lift type of the value in the slot.
    pub ty: DataType,
    /// Cranelift type used to load and store the slot.
    pub cl_ty: Type,
    /// A parameter or capture: it is never released by the function that
    /// receives it (a `cpy` parameter owns a retained copy and is released
    /// like a local instead).
    pub is_param: bool,
}

/// The runtime type tag of a resolved type (the constants in
/// `runtime/mod.rs`), or `None` for a type that has no runtime value
/// (`Unit`) or is not resolved.
pub(super) fn data_type_to_type_tag(data_type: &DataType) -> Option<i8> {
    use crate::runtime::*;
    Some(match data_type {
        DataType::Int => TYPE_INT,
        DataType::IntSubset(_) => TYPE_INT,
        DataType::Set { .. } => TYPE_SET,
        DataType::IntConstraint(_) => return None,
        DataType::Flt => TYPE_FLT,
        DataType::Bool => TYPE_BOOL,
        DataType::Str => TYPE_STR,
        DataType::List { .. } => TYPE_LIST,
        DataType::Map { .. } => TYPE_MAP,
        DataType::Range => TYPE_RANGE,
        DataType::Struct(_) | DataType::Enum(_) => TYPE_STRUCT,
        DataType::Fn { .. } => TYPE_CLOSURE,
        DataType::Unit | DataType::Unsolved | DataType::TypeRef(_) => return None,
    })
}

/// The Cranelift type a value of a resolved Lift type is held in: `I64` for
/// `Int` and `Bool`, `F64` for `Flt`, the pointer type for every heap type.
/// `None` for a type that has no value (`Unit`) or is not resolved.
pub(super) fn data_type_to_cranelift_type(
    data_type: &DataType,
    pointer_type: Type,
) -> Option<Type> {
    Some(match data_type {
        DataType::Int | DataType::IntSubset(_) | DataType::Bool => types::I64,
        DataType::IntConstraint(_) => return None,
        DataType::Flt => types::F64,
        DataType::Str
        | DataType::Set { .. }
        | DataType::List { .. }
        | DataType::Map { .. }
        | DataType::Range
        | DataType::Struct(_)
        | DataType::Enum(_)
        | DataType::Fn { .. } => pointer_type,
        DataType::Unit | DataType::Unsolved | DataType::TypeRef(_) => return None,
    })
}
