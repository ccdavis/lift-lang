//! LiftRange — runtime representation of integer ranges (start..end).
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`: every `LiftRange`
//! pointer must be null or live.
#![warn(unsafe_op_in_unsafe_fn)]

use std::io::Write;

use super::output::output_value;
use super::{runtime_error, REFCOUNT_UNDERFLOW};

/// Runtime representation of a range.
#[repr(C)]
pub struct LiftRange {
    pub refcount: i64,
    pub(crate) start: i64,
    pub(crate) end: i64,
}

/// Borrow a range; null is an internal error.
///
/// # Safety
/// `range` must be null or a live range that outlives the returned reference.
pub(crate) unsafe fn range_ref<'a>(range: *const LiftRange) -> &'a LiftRange {
    if range.is_null() {
        runtime_error("internal error: null range");
    }
    // SAFETY: non-null live range (contract).
    unsafe { &*range }
}

/// Create a range with refcount 1.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_range_new(start: i64, end: i64) -> *mut LiftRange {
    Box::into_raw(Box::new(LiftRange {
        refcount: 1,
        start,
        end,
    }))
}

/// The start bound.
///
/// # Safety
/// `range` must be a live range.
#[no_mangle]
pub unsafe extern "C" fn lift_range_start(range: *const LiftRange) -> i64 {
    // SAFETY: live range (contract).
    unsafe { range_ref(range) }.start
}

/// The end bound.
///
/// # Safety
/// `range` must be a live range.
#[no_mangle]
pub unsafe extern "C" fn lift_range_end(range: *const LiftRange) -> i64 {
    // SAFETY: live range (contract).
    unsafe { range_ref(range) }.end
}

/// Alias of [`lift_range_release`].
///
/// # Safety
/// As for `lift_range_release`.
#[no_mangle]
pub unsafe extern "C" fn lift_range_free(range: *mut LiftRange) {
    // SAFETY: forwarded contract.
    unsafe { lift_range_release(range) }
}

/// Increment the refcount (no-op for null).
///
/// # Safety
/// `range` must be null or a live range.
#[no_mangle]
pub unsafe extern "C" fn lift_range_retain(range: *mut LiftRange) {
    if range.is_null() {
        return;
    }
    // SAFETY: non-null live range (contract).
    unsafe { (*range).refcount += 1 };
}

/// Decrement the refcount, freeing the range when it reaches zero (no-op for
/// null). A count already at zero or below is an internal error.
///
/// # Safety
/// `range` must be null or a live range; after the final release it must not
/// be used again.
#[no_mangle]
pub unsafe extern "C" fn lift_range_release(range: *mut LiftRange) {
    if range.is_null() {
        return;
    }
    // SAFETY: non-null live range (contract).
    unsafe {
        match (*range).refcount {
            1 => drop(Box::from_raw(range)),
            n if n > 1 => (*range).refcount = n - 1,
            _ => runtime_error(REFCOUNT_UNDERFLOW),
        }
    }
}

/// Structural equality: same start and end. Two nulls are equal.
///
/// # Safety
/// Each argument must be null or a live range.
#[no_mangle]
pub unsafe extern "C" fn lift_range_eq(a: *const LiftRange, b: *const LiftRange) -> i8 {
    if a.is_null() || b.is_null() {
        return i8::from(a.is_null() && b.is_null());
    }
    // SAFETY: non-null live ranges (contract).
    let (r1, r2) = unsafe { (&*a, &*b) };
    i8::from(
        crate::sets::IntSet::interval(r1.start, r1.end)
            == crate::sets::IntSet::interval(r2.start, r2.end),
    )
}

/// Print a range as `start..end ` (with the trailing space `output` uses
/// between values).
///
/// # Safety
/// `range` must be a live range.
#[no_mangle]
pub unsafe extern "C" fn lift_output_range(range: *const LiftRange) {
    // SAFETY: live range (contract).
    let r = unsafe { range_ref(range) };
    output_value(|out| write!(out, "{}..{}", r.start, r.end));
}
