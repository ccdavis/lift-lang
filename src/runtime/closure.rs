//! Closure runtime: heap-allocated record carrying a function pointer plus
//! captured-environment values. Used so that lambdas-passed-as-values can
//! carry the variables they captured in their defining scope through to the
//! indirect call site.
//!
//! Calling convention for a closure value `c` of source type
//! `Fn(a: A, b: B): R`:
//!
//! 1. Load `c.fn_ptr` (a pointer to a per-lambda thunk) via
//!    `lift_closure_get_fn`.
//! 2. `call_indirect` the thunk with signature `(c, A, B) -> R`.
//! 3. The thunk reads each capture with `lift_closure_get_capture` and
//!    tail-calls the lambda body with `(A, B, captures...)`.
//!
//! This keeps direct calls of named functions cheap (they stay flat with
//! hidden capture params) while letting indirect calls through Fn-typed
//! values carry captures uniformly. JIT code never reads the record's fields
//! directly; it always goes through the accessors below.
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`: every `LiftClosure`
//! pointer must be null or live; heap-typed captures must be live values of
//! their tagged type.
#![warn(unsafe_op_in_unsafe_fn)]

use super::{
    is_heap_type_tag, release_heap_value, retain_heap_value, runtime_error, REFCOUNT_UNDERFLOW,
};

#[repr(C)]
pub struct LiftClosure {
    pub refcount: i64,
    pub fn_ptr: i64,
    pub captures: Vec<i64>,
    pub capture_types: Vec<i8>,
}

/// Borrow a closure; null is an internal error.
///
/// # Safety
/// `c` must be null or a live closure that outlives the returned reference.
unsafe fn closure_ref<'a>(c: *const LiftClosure) -> &'a LiftClosure {
    if c.is_null() {
        runtime_error("internal error: null closure");
    }
    // SAFETY: non-null live closure (contract).
    unsafe { &*c }
}

/// Create a closure with `n_captures` zeroed capture slots. A negative count
/// is an internal error.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_closure_new(fn_ptr: i64, n_captures: i64) -> *mut LiftClosure {
    let n = match usize::try_from(n_captures) {
        Ok(n) => n,
        Err(_) => runtime_error("internal error: negative closure capture count"),
    };
    Box::into_raw(Box::new(LiftClosure {
        refcount: 1,
        fn_ptr,
        captures: vec![0; n],
        capture_types: vec![0; n],
    }))
}

/// Store capture `i`. Heap captures are retained so the closure owns a
/// reference for its lifetime (released in `lift_closure_release`). An index
/// outside the capture slots is an internal error.
///
/// # Safety
/// `c` must be a live closure; a heap `val` must be a live value of type `tag`.
#[no_mangle]
pub unsafe extern "C" fn lift_closure_set_capture(c: *mut LiftClosure, i: i64, val: i64, tag: i8) {
    if c.is_null() {
        runtime_error("internal error: null closure");
    }
    // SAFETY: non-null live closure (contract).
    let closure = unsafe { &mut *c };
    let idx = match usize::try_from(i) {
        Ok(idx) if idx < closure.captures.len() => idx,
        _ => runtime_error("internal error: closure capture index out of range"),
    };
    if is_heap_type_tag(tag) {
        // SAFETY: live value of type `tag` (contract).
        unsafe { retain_heap_value(val, tag) };
    }
    closure.captures[idx] = val;
    closure.capture_types[idx] = tag;
}

/// Read capture `i` (borrowed: the closure keeps its reference, so thunks
/// treat it like a parameter and do not release it).
///
/// # Safety
/// `c` must be a live closure.
#[no_mangle]
pub unsafe extern "C" fn lift_closure_get_capture(c: *const LiftClosure, i: i64) -> i64 {
    // SAFETY: live closure (contract).
    let closure = unsafe { closure_ref(c) };
    match usize::try_from(i)
        .ok()
        .and_then(|idx| closure.captures.get(idx))
    {
        Some(&val) => val,
        None => runtime_error("internal error: closure capture index out of range"),
    }
}

/// The thunk pointer.
///
/// # Safety
/// `c` must be a live closure.
#[no_mangle]
pub unsafe extern "C" fn lift_closure_get_fn(c: *const LiftClosure) -> i64 {
    // SAFETY: live closure (contract).
    unsafe { closure_ref(c) }.fn_ptr
}

/// Increment the refcount (no-op for null).
///
/// # Safety
/// `c` must be null or a live closure.
#[no_mangle]
pub unsafe extern "C" fn lift_closure_retain(c: *mut LiftClosure) {
    if c.is_null() {
        return;
    }
    // SAFETY: non-null live closure (contract).
    unsafe { (*c).refcount += 1 };
}

/// Decrement the refcount, releasing heap captures and freeing the closure
/// when it reaches zero (no-op for null). A count already at zero or below is
/// an internal error.
///
/// # Safety
/// `c` must be null or a live closure; after the final release it must not be
/// used again.
#[no_mangle]
pub unsafe extern "C" fn lift_closure_release(c: *mut LiftClosure) {
    if c.is_null() {
        return;
    }
    // SAFETY: non-null live closure (contract).
    unsafe {
        match (*c).refcount {
            1 => {
                let owned = Box::from_raw(c);
                for (&val, &tag) in owned.captures.iter().zip(&owned.capture_types) {
                    if is_heap_type_tag(tag) {
                        release_heap_value(val, tag);
                    }
                }
            }
            n if n > 1 => (*c).refcount = n - 1,
            _ => runtime_error(REFCOUNT_UNDERFLOW),
        }
    }
}
