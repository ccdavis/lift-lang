// Closure runtime: heap-allocated record carrying a function pointer plus
// captured-environment values. Used so that lambdas-passed-as-values can
// carry the variables they captured in their defining scope through to the
// indirect call site.
//
// Calling convention for a closure value `c` of source type `Fn(A, B): R`:
//   1. Load `c.fn_ptr` (a pointer to a per-lambda thunk).
//   2. `call_indirect` the thunk with signature `(c, A, B) -> R`.
//   3. The thunk reads each capture from `c.captures[i]` and tail-calls the
//      lambda body with `(A, B, captures...)`.
// This keeps direct calls of named functions cheap (they stay flat with
// hidden capture params) while letting indirect calls through Fn-typed
// values carry captures uniformly.

use std::os::raw::c_void;

#[repr(C)]
pub struct LiftClosure {
    pub refcount: i64,
    pub fn_ptr: i64,
    pub captures: Box<Vec<i64>>,
    pub capture_types: Box<Vec<i8>>,
}

#[no_mangle]
pub unsafe extern "C" fn lift_closure_new(fn_ptr: i64, n_captures: i64) -> *mut LiftClosure {
    let n = n_captures as usize;
    let closure = Box::new(LiftClosure {
        refcount: 1,
        fn_ptr,
        captures: Box::new(vec![0i64; n]),
        capture_types: Box::new(vec![0i8; n]),
    });
    Box::into_raw(closure)
}

#[no_mangle]
pub unsafe extern "C" fn lift_closure_set_capture(
    c: *mut LiftClosure,
    i: i64,
    val: i64,
    tag: i8,
) {
    if c.is_null() {
        return;
    }
    let closure = &mut *c;
    let idx = i as usize;
    if idx < closure.captures.len() {
        // Retain heap captures so the closure owns a reference for its
        // lifetime. Released recursively in lift_closure_release.
        if super::is_heap_type_tag(tag) {
            super::retain_heap_value(val, tag);
        }
        closure.captures[idx] = val;
        closure.capture_types[idx] = tag;
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_closure_get_capture(c: *const LiftClosure, i: i64) -> i64 {
    if c.is_null() {
        return 0;
    }
    let closure = &*c;
    let idx = i as usize;
    if idx < closure.captures.len() {
        // Borrow: the closure still owns the capture. Callers (thunks) treat
        // the capture as a borrowed parameter and do not release it.
        closure.captures[idx]
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_closure_get_fn(c: *const LiftClosure) -> i64 {
    if c.is_null() {
        return 0;
    }
    (*c).fn_ptr
}

#[no_mangle]
pub unsafe extern "C" fn lift_closure_retain(c: *mut LiftClosure) {
    if c.is_null() {
        return;
    }
    (*c).refcount += 1;
}

#[no_mangle]
pub unsafe extern "C" fn lift_closure_release(c: *mut LiftClosure) {
    if c.is_null() {
        return;
    }
    let rc = &mut (*c).refcount;
    *rc -= 1;
    if *rc <= 0 {
        // Recursively release heap captures.
        let closure = &mut *c;
        for (i, &tag) in closure.capture_types.iter().enumerate() {
            if super::is_heap_type_tag(tag) {
                super::release_heap_value(closure.captures[i], tag);
            }
        }
        // Drop the Box so the struct (and its inner Boxes) are freed.
        let _ = Box::from_raw(c);
    }
}

// Marker so `c_void` import isn't seen as unused in some builds.
#[allow(dead_code)]
fn _keep_void() -> *const c_void {
    std::ptr::null()
}
