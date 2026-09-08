//! Set values own their contents; no borrowed strings or mutable members.
#![warn(unsafe_op_in_unsafe_fn)]
use super::*;
use crate::sets::{IntSet, SetValue};
use crate::syntax::Operator;
use std::io::Write;
use std::os::raw::c_char;

#[repr(C)]
pub struct LiftSet {
    pub refcount: i64,
    pub value: SetValue,
}

fn allocate(value: SetValue) -> *mut LiftSet {
    Box::into_raw(Box::new(LiftSet { refcount: 1, value }))
}

/// # Safety
/// `value` is live for `tag` (Set, Range or List).
pub unsafe extern "C" fn lift_set_from(value: i64, tag: i8) -> *mut LiftSet {
    let s = unsafe {
        match tag {
            TYPE_SET => (*(value as *const LiftSet)).value.clone(),
            TYPE_RANGE => {
                let r = &*(value as *const LiftRange);
                SetValue::Int(IntSet::interval(r.start, r.end))
            }
            TYPE_LIST => {
                let l = &*(value as *const LiftList);
                match l.elem_type {
                    TYPE_INT => SetValue::Int(
                        l.elements
                            .iter()
                            .fold(IntSet::default(), |s, &n| s.union(&IntSet::interval(n, n))),
                    ),
                    TYPE_BOOL => SetValue::Bool(l.elements.iter().map(|&n| n != 0).collect()),
                    TYPE_STR => SetValue::Str(
                        l.elements
                            .iter()
                            .map(|&n| super::strings::str_view(n as *const c_char).to_owned())
                            .collect(),
                    ),
                    _ => runtime_error("unsupported set member type"),
                }
            }
            _ => runtime_error("set requires a list, range or set"),
        }
    };
    allocate(s)
}

/// # Safety
/// Both operands are live sets. Opcode is 0 (union), 1 (intersection), 2 (difference).
pub unsafe extern "C" fn lift_set_algebra(
    a: *const LiftSet,
    b: *const LiftSet,
    op: i8,
) -> *mut LiftSet {
    let op = match op {
        0 => Operator::Union,
        1 => Operator::Intersection,
        2 => Operator::Difference,
        _ => runtime_error("invalid set opcode"),
    };
    allocate(unsafe { (*a).value.algebra(&(*b).value, &op) }.unwrap_or_else(|e| runtime_error(&e)))
}

/// # Safety
/// Both operands are live sets.
pub unsafe extern "C" fn lift_set_subset(a: *const LiftSet, b: *const LiftSet) -> i8 {
    i8::from(unsafe { (*a).value.is_subset(&(*b).value) }.unwrap_or_else(|e| runtime_error(&e)))
}

/// # Safety
/// `s` is a live set; `n` is a live member of its base type.
pub unsafe extern "C" fn lift_set_contains(s: *const LiftSet, n: i64) -> i8 {
    i8::from(unsafe {
        match &(*s).value {
            SetValue::Int(s) => s.contains(n),
            SetValue::Bool(s) => s.contains(&(n != 0)),
            SetValue::Str(s) => s.contains(super::strings::str_view(n as *const c_char)),
        }
    })
}

/// # Safety
/// Both operands are live sets.
pub unsafe extern "C" fn lift_set_eq(a: *const LiftSet, b: *const LiftSet) -> i8 {
    i8::from(unsafe { (*a).value == (*b).value })
}
/// # Safety
/// `s` is a live set.
pub unsafe extern "C" fn lift_set_len(s: *const LiftSet) -> i64 {
    unsafe { (*s).value.len() }.unwrap_or_else(|e| runtime_error(&e))
}
/// # Safety
/// `s` is null or a live set.
pub unsafe extern "C" fn lift_set_retain(s: *mut LiftSet) {
    if !s.is_null() {
        unsafe {
            (*s).refcount += 1;
        }
    }
}
/// # Safety
/// `s` is null or a live set whose reference is relinquished.
pub unsafe extern "C" fn lift_set_release(s: *mut LiftSet) {
    if !s.is_null() {
        unsafe {
            match (*s).refcount {
                1 => drop(Box::from_raw(s)),
                n if n > 1 => (*s).refcount -= 1,
                _ => runtime_error(REFCOUNT_UNDERFLOW),
            }
        }
    }
}
/// # Safety
/// `s` is a live set.
pub unsafe extern "C" fn lift_output_set(s: *const LiftSet) {
    super::output::output_value(|out| write!(out, "{}", unsafe { &(*s).value }));
}
