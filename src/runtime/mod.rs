// Runtime library for the Lift compiler.
//
// These functions are called from JIT-compiled code to handle heap-allocated
// types. The module is split by concern; this file holds cross-cutting
// constants (type tags, heap-dispatch helpers) and re-exports every public
// item so external callers can keep using `crate::runtime::lift_*` names.
//
// Layout:
// - `strings`  — refcounted strings, immortal literal pool, str ops, string methods
// - `lists`    — LiftList + list ops + list methods
// - `maps`     — LiftMap + MapKey + map ops + map methods
// - `range`    — LiftRange + range ops + range output
// - `structs`  — LiftStruct + struct ops + struct equality
// - `closure`  — LiftClosure (refcount + thunk pointer + captures)
// - `output`   — `lift_output_*` and the shared format_*_inline helpers
//
// Threading: this runtime is **single-threaded only**. Refcount fields use
// plain non-atomic `i64` reads/writes; the immortal string pool lives in
// thread-local storage. Compiling for multi-threaded use would require
// switching the refcount fields to atomics (or using thread-local arenas
// per worker) and rethinking the immortal pool's thread-local design.

mod closure;
mod lists;
mod maps;
mod output;
mod range;
mod strings;
mod structs;

pub use closure::*;
pub use lists::*;
pub use maps::*;
pub use output::*;
pub use range::*;
pub use strings::*;
pub use structs::*;

use std::os::raw::c_char;

// Type tags used to discriminate heterogeneous values stored in collections.
// Must agree with `data_type_to_type_tag` in src/cranelift/types.rs.
pub const TYPE_INT: i8 = 0;
pub const TYPE_FLT: i8 = 1;
pub const TYPE_BOOL: i8 = 2;
pub const TYPE_STR: i8 = 3;
pub const TYPE_LIST: i8 = 4;
pub const TYPE_MAP: i8 = 5;
pub const TYPE_RANGE: i8 = 6;
pub const TYPE_STRUCT: i8 = 7;
pub const TYPE_CLOSURE: i8 = 8;

/// True when the type tag denotes a heap-allocated, refcounted value.
pub(crate) fn is_heap_type_tag(tag: i8) -> bool {
    tag >= TYPE_STR
}

/// Print a runtime error and abort. Use this from `extern "C"` runtime
/// functions instead of `panic!`, since unwinding across the FFI boundary
/// (and through JIT-emitted code) is undefined behaviour.
pub(crate) fn runtime_error(msg: &str) -> ! {
    eprintln!("Runtime error: {}", msg);
    std::process::exit(1);
}

/// Retain a heap-allocated value based on its type tag.
pub(crate) unsafe fn retain_heap_value(val: i64, type_tag: i8) {
    match type_tag {
        TYPE_STR => lift_str_retain(val as *mut c_char),
        TYPE_LIST => lift_list_retain(val as *mut LiftList),
        TYPE_MAP => lift_map_retain(val as *mut LiftMap),
        TYPE_RANGE => lift_range_retain(val as *mut LiftRange),
        TYPE_STRUCT => lift_struct_retain(val as *mut LiftStruct),
        TYPE_CLOSURE => lift_closure_retain(val as *mut LiftClosure),
        _ => {}
    }
}

/// Release a heap-allocated value based on its type tag.
pub(crate) unsafe fn release_heap_value(val: i64, type_tag: i8) {
    match type_tag {
        TYPE_STR => lift_str_release(val as *mut c_char),
        TYPE_LIST => lift_list_release(val as *mut LiftList),
        TYPE_MAP => lift_map_release(val as *mut LiftMap),
        TYPE_RANGE => lift_range_release(val as *mut LiftRange),
        TYPE_STRUCT => lift_struct_release(val as *mut LiftStruct),
        TYPE_CLOSURE => lift_closure_release(val as *mut LiftClosure),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_string_concat() {
        unsafe {
            let s1 = make_lift_string("Hello");
            let s2 = make_lift_string(" World");

            let result = lift_str_concat(s1, s2);
            assert!(!result.is_null());

            let c_str = std::ffi::CStr::from_ptr(result);
            assert_eq!(c_str.to_str().unwrap(), "'Hello World'");

            free_lift_string(s1);
            free_lift_string(s2);
            free_lift_string(result);
        }
    }

    #[test]
    fn test_string_length() {
        unsafe {
            let s = make_lift_string("Hello");
            let len = lift_str_len(s);
            assert_eq!(len, 5);
            free_lift_string(s);
        }
    }

    #[test]
    fn test_string_equality() {
        unsafe {
            let s1 = make_lift_string("test");
            let s2 = make_lift_string("test");
            let s3 = make_lift_string("other");

            assert_eq!(lift_str_eq(s1, s2), 1);
            assert_eq!(lift_str_eq(s1, s3), 0);

            free_lift_string(s1);
            free_lift_string(s2);
            free_lift_string(s3);
        }
    }
}
