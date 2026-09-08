//! Runtime library for the Lift compiler.
//!
//! These functions are called from JIT-compiled code to handle heap-allocated
//! types. The module is split by concern; this file holds cross-cutting
//! constants (type tags, heap-dispatch helpers), the shared semantic helpers
//! both backends use (`checked_range`, `char_substring`), and re-exports every
//! public item so external callers can keep using `crate::runtime::lift_*`
//! names.
//!
//! Layout:
//! - `strings`  — refcounted strings, immortal literal pool, str ops, string methods
//! - `lists`    — LiftList + list ops + list methods
//! - `maps`     — LiftMap + MapKey + map ops + map methods
//! - `range`    — LiftRange + range ops + range output
//! - `structs`  — LiftStruct + struct ops + struct equality
//! - `closure`  — LiftClosure (refcount + thunk pointer + captures)
//! - `output`   — `lift_output_*` and the shared format_*_inline helpers
//!
//! Threading: this runtime is **single-threaded only**. Refcount fields use
//! plain non-atomic `i64` reads/writes; the immortal string pool lives in
//! thread-local storage. Compiling for multi-threaded use would require
//! switching the refcount fields to atomics (or using thread-local arenas
//! per worker) and rethinking the immortal pool's thread-local design.
//!
//! # Safety
//!
//! Every `extern "C"` function in this module is `unsafe` because it is
//! called with raw pointers produced by JIT-emitted code. The contract shared
//! by all of them is:
//!
//! - A `*const c_char` / `*mut c_char` argument is either null or points at
//!   the data bytes of a live Lift string allocated by this runtime (by
//!   `lift_str_literal`, `lift_str_new`, or any string-producing runtime
//!   function). A 16-byte header `[refcount: i64][len: i64]` precedes the
//!   bytes, which are valid UTF-8 and NUL-terminated. The only exceptions are
//!   the inputs of `lift_str_literal` and `lift_str_new`, which are plain
//!   NUL-terminated UTF-8 byte strings materialised by codegen.
//! - A `LiftList` / `LiftMap` / `LiftRange` / `LiftStruct` / `LiftClosure`
//!   pointer argument is either null or points at a live value created by the
//!   matching `lift_*_new` function and not yet freed.
//! - A null pointer where a value is required is an internal error (a codegen
//!   bug); it terminates the process through [`runtime_error`] and is never
//!   undefined behaviour. Retain/release accept null as a no-op.
//! - Everything is single-threaded (see above).
//!
//! Individual functions document only what they add to this contract.

mod closure;
mod iteration;
mod lists;
mod maps;
mod output;
mod range;
mod sets;
mod strings;
mod structs;

pub use closure::*;
pub use iteration::*;
pub use lists::*;
pub use maps::*;
pub use output::*;
pub use range::*;
pub use sets::*;
pub use strings::*;
pub use structs::*;

use std::io::Write;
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
pub const TYPE_SET: i8 = 9;

/// True when the type tag denotes a heap-allocated, refcounted value.
pub(crate) fn is_heap_type_tag(tag: i8) -> bool {
    tag >= TYPE_STR
}

/// Print a runtime error and terminate the process with status 1. Use this
/// from `extern "C"` runtime functions instead of `panic!`, since unwinding
/// across the FFI boundary (and through JIT-emitted code) is undefined
/// behaviour.
///
/// Buffered program output is flushed first so that everything the program
/// printed before the error appears, in order, ahead of the message.
pub(crate) fn runtime_error(msg: &str) -> ! {
    let _ = std::io::stdout().flush();
    eprintln!("Runtime error: {}", msg);
    std::process::exit(1);
}

/// Message used for refcount underflow in every `lift_*_release`.
pub(crate) const REFCOUNT_UNDERFLOW: &str = "internal error: refcount underflow";

// ----- Shared semantics ------------------------------------------------------
//
// The rules below are the single definition of the range and character
// semantics for `substring` and `slice`; the interpreter (`syntax.rs`) and the
// JIT runtime both call them so the two backends cannot drift apart.

/// Validate the `start`/`end` arguments of `substring` and `slice` against a
/// length: they must satisfy `0 <= start <= end <= len` (indices are
/// characters for strings, elements for lists). Returns the range as `usize`
/// or the error message for the given method name, e.g.
/// `"substring indices out of range: start=3, end=1, length=5"`.
pub fn checked_range(
    what: &str,
    start: i64,
    end: i64,
    len: usize,
) -> Result<(usize, usize), String> {
    let in_range = |i: i64| i >= 0 && (i as u64) <= (len as u64);
    if in_range(start) && in_range(end) && start <= end {
        Ok((start as usize, end as usize))
    } else {
        Err(format!(
            "{what} indices out of range: start={start}, end={end}, length={len}"
        ))
    }
}

/// The substring of `s` between character indices `start` and `end`, checked
/// with [`checked_range`] against the character count of `s`.
pub fn char_substring(s: &str, start: i64, end: i64) -> Result<&str, String> {
    let char_count = s.chars().count();
    let (start, end) = checked_range("substring", start, end, char_count)?;
    let byte_at = |char_index: usize| {
        s.char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(s.len())
    };
    Ok(&s[byte_at(start)..byte_at(end)])
}

// ----- Heap dispatch ---------------------------------------------------------

/// Retain a heap-allocated value based on its type tag.
///
/// # Safety
/// `val` must be null or a live value of the type named by `type_tag`.
#[warn(unsafe_op_in_unsafe_fn)]
pub(crate) unsafe fn retain_heap_value(val: i64, type_tag: i8) {
    unsafe {
        match type_tag {
            TYPE_STR => lift_str_retain(val as *mut c_char),
            TYPE_LIST => lift_list_retain(val as *mut LiftList),
            TYPE_MAP => lift_map_retain(val as *mut LiftMap),
            TYPE_RANGE => lift_range_retain(val as *mut LiftRange),
            TYPE_SET => lift_set_retain(val as *mut LiftSet),
            TYPE_STRUCT => lift_struct_retain(val as *mut LiftStruct),
            TYPE_CLOSURE => lift_closure_retain(val as *mut LiftClosure),
            _ => {}
        }
    }
}

/// Release a heap-allocated value based on its type tag.
///
/// # Safety
/// `val` must be null or a live value of the type named by `type_tag`.
#[warn(unsafe_op_in_unsafe_fn)]
pub(crate) unsafe fn release_heap_value(val: i64, type_tag: i8) {
    unsafe {
        match type_tag {
            TYPE_STR => lift_str_release(val as *mut c_char),
            TYPE_LIST => lift_list_release(val as *mut LiftList),
            TYPE_MAP => lift_map_release(val as *mut LiftMap),
            TYPE_RANGE => lift_range_release(val as *mut LiftRange),
            TYPE_SET => lift_set_release(val as *mut LiftSet),
            TYPE_STRUCT => lift_struct_release(val as *mut LiftStruct),
            TYPE_CLOSURE => lift_closure_release(val as *mut LiftClosure),
            _ => {}
        }
    }
}

/// Structural equality of two type-tagged values, as defined by
/// `docs/SEMANTICS.md`: numbers and booleans by value (floats with IEEE
/// `==`), strings by content, lists element-wise, maps entry-wise, ranges by
/// bounds, structs field by field. Values of different types are never equal.
/// Closures compare by identity.
///
/// # Safety
/// Each value must be null or live for its type tag.
#[warn(unsafe_op_in_unsafe_fn)]
pub(crate) unsafe fn values_equal(a: i64, tag_a: i8, b: i64, tag_b: i8) -> bool {
    if tag_a != tag_b {
        return false;
    }
    unsafe {
        match tag_a {
            TYPE_INT | TYPE_BOOL => a == b,
            TYPE_FLT => f64::from_bits(a as u64) == f64::from_bits(b as u64),
            TYPE_STR => lift_str_eq(a as *const c_char, b as *const c_char) != 0,
            TYPE_LIST => lift_list_eq(a as *const LiftList, b as *const LiftList) != 0,
            TYPE_MAP => lift_map_eq(a as *const LiftMap, b as *const LiftMap) != 0,
            TYPE_RANGE => lift_range_eq(a as *const LiftRange, b as *const LiftRange) != 0,
            TYPE_SET => lift_set_eq(a as *const LiftSet, b as *const LiftSet) != 0,
            TYPE_STRUCT => lift_struct_eq(a as *const LiftStruct, b as *const LiftStruct) != 0,
            _ => a == b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    unsafe fn content(ptr: *const c_char) -> String {
        CStr::from_ptr(ptr).to_str().unwrap().to_string()
    }

    #[test]
    fn test_string_concat() {
        unsafe {
            let s1 = make_lift_string("Hello");
            let s2 = make_lift_string(" World");

            let result = lift_str_concat(s1, s2);
            assert!(!result.is_null());
            assert_eq!(content(result), "Hello World");
            assert_eq!(str_byte_len(result), 11);

            free_lift_string(s1);
            free_lift_string(s2);
            free_lift_string(result);
        }
    }

    #[test]
    fn test_string_length_counts_characters() {
        unsafe {
            let s = make_lift_string("héllo");
            assert_eq!(lift_str_len(s), 5);
            assert_eq!(str_byte_len(s), 6);
            free_lift_string(s);

            let empty = make_lift_string("");
            assert_eq!(lift_str_len(empty), 0);
            assert_eq!(lift_str_is_empty(empty), 1);
            free_lift_string(empty);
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

    #[test]
    fn test_string_header_layout() {
        unsafe {
            let s = make_lift_string("héllo");
            let base = s as *const u8;
            // [refcount: i64][len: i64] immediately precede the data bytes.
            assert_eq!(*(base.sub(16) as *const i64), 1);
            assert_eq!(*(base.sub(8) as *const i64), 6);
            assert_eq!(*base.add(6), 0, "NUL terminator follows the bytes");
            assert_eq!(*base, b'h');

            lift_str_retain(s);
            assert_eq!(*(base.sub(16) as *const i64), 2);
            lift_str_release(s);
            assert_eq!(*(base.sub(16) as *const i64), 1);
            free_lift_string(s);
        }
    }

    #[test]
    fn test_literal_pool_is_immortal_and_deduplicated() {
        unsafe {
            let raw = std::ffi::CString::new("pooled").unwrap();
            let a = lift_str_literal(raw.as_ptr());
            let b = lift_str_literal(raw.as_ptr());
            assert_eq!(a, b, "identical literals share one allocation");
            assert_eq!(content(a), "pooled");
            let rc = (a as *const u8).sub(16) as *const i64;
            assert_eq!(*rc, i64::MIN);
            lift_str_retain(a);
            lift_str_release(a);
            lift_str_release(a);
            assert_eq!(*rc, i64::MIN, "retain/release are no-ops on immortals");
            lift_str_pool_cleanup();
        }
    }

    #[test]
    fn test_checked_range() {
        assert_eq!(checked_range("slice", 0, 0, 0), Ok((0, 0)));
        assert_eq!(checked_range("slice", 0, 5, 5), Ok((0, 5)));
        assert_eq!(checked_range("slice", 2, 2, 5), Ok((2, 2)));
        assert_eq!(checked_range("slice", 1, 4, 5), Ok((1, 4)));
        assert_eq!(
            checked_range("substring", 3, 1, 5),
            Err("substring indices out of range: start=3, end=1, length=5".to_string())
        );
        assert!(checked_range("slice", -1, 2, 5).is_err());
        assert!(checked_range("slice", 0, 6, 5).is_err());
        assert!(checked_range("slice", 0, -1, 5).is_err());
        assert!(checked_range("slice", i64::MIN, i64::MAX, 5).is_err());
    }

    #[test]
    fn test_char_substring() {
        assert_eq!(char_substring("héllo", 1, 3), Ok("él"));
        assert_eq!(char_substring("héllo", 0, 5), Ok("héllo"));
        assert_eq!(char_substring("héllo", 5, 5), Ok(""));
        assert_eq!(
            char_substring("héllo", 3, 1),
            Err("substring indices out of range: start=3, end=1, length=5".to_string())
        );
    }

    #[test]
    fn test_substring_split_replace() {
        unsafe {
            let s = make_lift_string("héllo wörld");
            let sub = lift_str_substring(s, 6, 11);
            assert_eq!(content(sub), "wörld");
            free_lift_string(sub);

            let space = make_lift_string(" ");
            let parts = lift_str_split(s, space);
            assert_eq!(lift_list_len(parts), 2);
            let second = lift_list_get(parts, 1);
            assert_eq!(content(second as *const c_char), "wörld");
            lift_str_release(second as *mut c_char);

            let comma = make_lift_string(",");
            let joined = lift_list_join(parts, comma);
            assert_eq!(content(joined), "héllo,wörld");
            free_lift_string(joined);
            lift_list_release(parts);

            let old = make_lift_string("l");
            let new = make_lift_string("LL");
            let replaced = lift_str_replace(s, old, new);
            assert_eq!(content(replaced), "héLLLLo wörLLd");
            free_lift_string(replaced);

            let upper = lift_str_upper(s);
            assert_eq!(content(upper), "HÉLLO WÖRLD");
            free_lift_string(upper);

            free_lift_string(old);
            free_lift_string(new);
            free_lift_string(comma);
            free_lift_string(space);
            free_lift_string(s);
        }
    }

    #[test]
    fn test_list_equality_and_float_contains() {
        unsafe {
            let a = lift_list_new(2, TYPE_FLT);
            lift_list_set(a, 0, 1.5f64.to_bits() as i64);
            lift_list_set(a, 1, (-0.0f64).to_bits() as i64);
            let b = lift_list_new(2, TYPE_FLT);
            lift_list_set(b, 0, 1.5f64.to_bits() as i64);
            lift_list_set(b, 1, 0.0f64.to_bits() as i64);
            // -0.0 == 0.0 under IEEE, so the lists are equal and contains finds it.
            assert_eq!(lift_list_eq(a, b), 1);
            assert_eq!(lift_list_contains(a, 0.0f64.to_bits() as i64), 1);
            assert_eq!(lift_list_contains(a, 2.0f64.to_bits() as i64), 0);

            let c = lift_list_new(1, TYPE_FLT);
            lift_list_set(c, 0, 1.5f64.to_bits() as i64);
            assert_eq!(lift_list_eq(a, c), 0);

            let nested1 = lift_list_new(1, TYPE_LIST);
            lift_list_retain(a);
            lift_list_set(nested1, 0, a as i64);
            let nested2 = lift_list_new(1, TYPE_LIST);
            lift_list_retain(b);
            lift_list_set(nested2, 0, b as i64);
            assert_eq!(lift_list_eq(nested1, nested2), 1);

            lift_list_release(nested1);
            lift_list_release(nested2);
            lift_list_release(a);
            lift_list_release(b);
            lift_list_release(c);
        }
    }

    #[test]
    fn test_map_string_keys_and_ordering() {
        unsafe {
            let m = lift_map_new(0, TYPE_STR, TYPE_INT);
            let k_b = make_lift_string("b");
            let k_a = make_lift_string("a");
            let k_c = make_lift_string("c");
            lift_map_set(m, k_b as i64, 2);
            lift_map_set(m, k_a as i64, 1);
            lift_map_set(m, k_c as i64, 3);
            lift_map_set(m, k_a as i64, 10); // overwrite, no new entry
            assert_eq!(lift_map_len(m), 3);

            let k_a2 = make_lift_string("a");
            assert_eq!(lift_map_get(m, k_a2 as i64), 10);
            assert_eq!(lift_map_contains_key(m, k_a2 as i64), 1);
            let missing = make_lift_string("zz");
            assert_eq!(lift_map_contains_key(m, missing as i64), 0);

            // keys() and values() come out in key order.
            let keys = lift_map_keys(m);
            assert_eq!(lift_list_len(keys), 3);
            let first = lift_list_get(keys, 0);
            assert_eq!(content(first as *const c_char), "a");
            lift_str_release(first as *mut c_char);
            lift_list_release(keys);
            let values = lift_map_values(m);
            assert_eq!(lift_list_get(values, 0), 10);
            assert_eq!(lift_list_get(values, 2), 3);
            lift_list_release(values);

            let m2 = lift_map_new(0, TYPE_STR, TYPE_INT);
            lift_map_set(m2, k_c as i64, 3);
            lift_map_set(m2, k_a as i64, 10);
            lift_map_set(m2, k_b as i64, 2);
            assert_eq!(lift_map_eq(m, m2), 1);
            lift_map_set(m2, k_b as i64, 0);
            assert_eq!(lift_map_eq(m, m2), 0);

            for k in [k_a, k_b, k_c, k_a2, missing] {
                free_lift_string(k);
            }
            lift_map_release(m);
            lift_map_release(m2);
        }
    }

    #[test]
    fn test_int_map_orders_by_value_not_text() {
        unsafe {
            let m = lift_map_new(0, TYPE_INT, TYPE_INT);
            lift_map_set(m, 10, 0);
            lift_map_set(m, 2, 0);
            lift_map_set(m, 1, 0);
            let keys = lift_map_keys(m);
            assert_eq!(lift_list_get(keys, 0), 1);
            assert_eq!(lift_list_get(keys, 1), 2);
            assert_eq!(lift_list_get(keys, 2), 10);
            lift_list_release(keys);
            lift_map_release(m);
        }
    }

    #[test]
    fn test_range_equality() {
        unsafe {
            let a = lift_range_new(1, 10);
            let b = lift_range_new(1, 10);
            let c = lift_range_new(1, 11);
            assert_eq!(lift_range_eq(a, b), 1);
            assert_eq!(lift_range_eq(a, c), 0);
            assert!(values_equal(a as i64, TYPE_RANGE, b as i64, TYPE_RANGE));
            assert!(!values_equal(a as i64, TYPE_RANGE, a as i64, TYPE_INT));
            lift_range_release(a);
            lift_range_release(b);
            lift_range_release(c);
        }
    }

    #[test]
    fn test_closure_captures() {
        unsafe {
            let s = make_lift_string("captured");
            let c = lift_closure_new(0x1234, 2);
            lift_closure_set_capture(c, 0, 42, TYPE_INT);
            lift_closure_set_capture(c, 1, s as i64, TYPE_STR);
            assert_eq!(*((s as *const u8).sub(16) as *const i64), 2);
            assert_eq!(lift_closure_get_fn(c), 0x1234);
            assert_eq!(lift_closure_get_capture(c, 0), 42);
            assert_eq!(lift_closure_get_capture(c, 1), s as i64);
            lift_closure_retain(c);
            lift_closure_release(c);
            lift_closure_release(c);
            assert_eq!(*((s as *const u8).sub(16) as *const i64), 1);
            free_lift_string(s);
        }
    }
}
