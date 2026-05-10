// Refcounted strings, immortal literal pool, basic string ops, and string methods.
//
// Memory layout: [refcount: i64][string bytes with null terminator]
// The pointer returned to JIT code points to the string data (after the
// 8-byte header). Callers continue to see *const c_char as before.
//
// Immortal strings (literals) live in a thread-local pool and are marked with
// `refcount = i64::MIN`; retain/release are no-ops for them, so the most
// common kind of string has zero refcount overhead at runtime.

use std::alloc::{self, Layout};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::raw::c_char;

use super::{lists::LiftList, TYPE_STR};

/// Sentinel refcount value marking an immortal (never-freed) string.
const IMMORTAL_REFCOUNT: i64 = i64::MIN;

thread_local! {
    static STRING_POOL: RefCell<HashMap<Vec<u8>, *mut c_char>> = RefCell::new(HashMap::new());
}

/// Allocate a refcounted string. Returns pointer to string data (after refcount header).
pub(crate) unsafe fn alloc_rc_string(s: &str) -> *mut c_char {
    let bytes = s.as_bytes();
    let total = 8 + bytes.len() + 1; // refcount + data + null terminator
    let layout = Layout::from_size_align(total, 8).unwrap();
    let ptr = alloc::alloc(layout);
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    *(ptr as *mut i64) = 1; // refcount = 1
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.add(8), bytes.len());
    *ptr.add(8 + bytes.len()) = 0; // null terminator
    ptr.add(8) as *mut c_char
}

/// Get pointer to the refcount of a refcounted string (8 bytes before the data).
unsafe fn rc_string_header(ptr: *const c_char) -> *mut i64 {
    (ptr as *mut u8).sub(8) as *mut i64
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_retain(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    let rc = rc_string_header(ptr);
    if *rc < 0 {
        return; // Immortal string — skip refcount
    }
    *rc += 1;
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_release(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    let rc = rc_string_header(ptr);
    if *rc < 0 {
        return; // Immortal string — skip refcount
    }
    *rc -= 1;
    if *rc <= 0 {
        let c_str = std::ffi::CStr::from_ptr(ptr);
        let len = c_str.to_bytes_with_nul().len();
        let total = 8 + len;
        let layout = Layout::from_size_align(total, 8).unwrap();
        alloc::dealloc((ptr as *mut u8).sub(8), layout);
    }
}

/// Create or retrieve an immortal string literal from the pool.
/// Identical literals share the same allocation. Retain/release are no-ops.
/// Hot path does zero allocations (slice-based lookup).
#[no_mangle]
pub unsafe extern "C" fn lift_str_literal(ptr: *const c_char) -> *mut c_char {
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    // Build a byte slice directly from the pointer — no allocation
    let c_str = std::ffi::CStr::from_ptr(ptr);
    let key_bytes = c_str.to_bytes(); // &[u8], no null terminator, no alloc
    let bytes_with_nul = c_str.to_bytes_with_nul();

    STRING_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();

        // Hot path: lookup by &[u8] slice — Vec<u8> implements Borrow<[u8]>
        if let Some(&existing) = pool.get(key_bytes) {
            return existing;
        }

        // Cold path: first occurrence — allocate the immortal string
        let total = 8 + bytes_with_nul.len(); // refcount + data with null terminator
        let layout = Layout::from_size_align(total, 8).unwrap();
        let raw = alloc::alloc(layout);
        if raw.is_null() {
            return std::ptr::null_mut();
        }
        *(raw as *mut i64) = IMMORTAL_REFCOUNT;
        std::ptr::copy_nonoverlapping(bytes_with_nul.as_ptr(), raw.add(8), bytes_with_nul.len());
        let result = raw.add(8) as *mut c_char;
        pool.insert(key_bytes.to_vec(), result); // Only allocate key Vec on miss
        result
    })
}

/// Free all immortal string literals. Call after JIT execution is complete.
#[no_mangle]
pub unsafe extern "C" fn lift_str_pool_cleanup() {
    STRING_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        for (_key, ptr) in pool.drain() {
            let c_str = std::ffi::CStr::from_ptr(ptr);
            let len = c_str.to_bytes_with_nul().len();
            let total = 8 + len;
            let layout = Layout::from_size_align(total, 8).unwrap();
            alloc::dealloc((ptr as *mut u8).sub(8), layout);
        }
    });
}

// ----- Basic string ops --------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn lift_str_new(ptr: *const c_char) -> *mut c_char {
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(ptr);
    if let Ok(s) = c_str.to_str() {
        return alloc_rc_string(s);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_concat(s1: *const c_char, s2: *const c_char) -> *mut c_char {
    if s1.is_null() || s2.is_null() {
        return std::ptr::null_mut();
    }

    let str1 = std::ffi::CStr::from_ptr(s1);
    let str2 = std::ffi::CStr::from_ptr(s2);

    if let (Ok(s1), Ok(s2)) = (str1.to_str(), str2.to_str()) {
        let s1_trimmed = s1.trim_matches('\'');
        let s2_trimmed = s2.trim_matches('\'');
        let result = format!("'{}{}'", s1_trimmed, s2_trimmed);
        return alloc_rc_string(&result);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_len(ptr: *const c_char) -> i64 {
    if ptr.is_null() {
        return 0;
    }
    let c_str = std::ffi::CStr::from_ptr(ptr);
    if let Ok(s) = c_str.to_str() {
        // Don't count the quotes
        let trimmed = s.trim_matches('\'');
        return trimmed.len() as i64;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_free(ptr: *mut c_char) {
    lift_str_release(ptr);
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_eq(s1: *const c_char, s2: *const c_char) -> i8 {
    if s1.is_null() && s2.is_null() {
        return 1;
    }
    if s1.is_null() || s2.is_null() {
        return 0;
    }

    let str1 = std::ffi::CStr::from_ptr(s1);
    let str2 = std::ffi::CStr::from_ptr(s2);

    if str1 == str2 {
        1
    } else {
        0
    }
}

// ----- Test helpers ----------------------------------------------------------

/// Create a Lift string from a Rust string (for testing).
#[allow(dead_code)]
pub unsafe fn make_lift_string(s: &str) -> *mut c_char {
    let with_quotes = format!("'{}'", s);
    alloc_rc_string(&with_quotes)
}

/// Free a Lift string (for testing).
#[allow(dead_code)]
pub unsafe fn free_lift_string(ptr: *mut c_char) {
    lift_str_release(ptr);
}

// ----- String methods --------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn lift_str_upper(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    if let Ok(rust_str) = c_str.to_str() {
        let trimmed = rust_str.trim_matches('\'');
        let result = format!("'{}'", trimmed.to_uppercase());
        return alloc_rc_string(&result);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_lower(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    if let Ok(rust_str) = c_str.to_str() {
        let trimmed = rust_str.trim_matches('\'');
        let result = format!("'{}'", trimmed.to_lowercase());
        return alloc_rc_string(&result);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_substring(s: *const c_char, start: i64, end: i64) -> *mut c_char {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    if let Ok(rust_str) = c_str.to_str() {
        let trimmed = rust_str.trim_matches('\'');
        let start_idx = start.max(0) as usize;
        let end_idx = end.min(trimmed.len() as i64) as usize;
        if start_idx <= end_idx && end_idx <= trimmed.len() {
            let result = format!("'{}'", &trimmed[start_idx..end_idx]);
            return alloc_rc_string(&result);
        }
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_contains(s: *const c_char, needle: *const c_char) -> i8 {
    if s.is_null() || needle.is_null() {
        return 0;
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    let c_needle = std::ffi::CStr::from_ptr(needle);
    if let (Ok(rust_str), Ok(rust_needle)) = (c_str.to_str(), c_needle.to_str()) {
        let trimmed = rust_str.trim_matches('\'');
        let needle_trimmed = rust_needle.trim_matches('\'');
        return if trimmed.contains(needle_trimmed) {
            1
        } else {
            0
        };
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_trim(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    if let Ok(rust_str) = c_str.to_str() {
        let trimmed = rust_str.trim_matches('\'').trim();
        let result = format!("'{}'", trimmed);
        return alloc_rc_string(&result);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_split(
    s: *const c_char,
    delimiter: *const c_char,
) -> *mut LiftList {
    if s.is_null() || delimiter.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    let c_delim = std::ffi::CStr::from_ptr(delimiter);
    if let (Ok(rust_str), Ok(rust_delim)) = (c_str.to_str(), c_delim.to_str()) {
        let trimmed = rust_str.trim_matches('\'');
        let delim_trimmed = rust_delim.trim_matches('\'');
        let parts: Vec<i64> = trimmed
            .split(delim_trimmed)
            .map(|part| {
                let formatted = format!("'{}'", part);
                alloc_rc_string(&formatted) as i64
            })
            .collect();

        let list = Box::new(LiftList {
            refcount: 1,
            elements: parts,
            elem_type: TYPE_STR,
        });
        return Box::into_raw(list);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_replace(
    s: *const c_char,
    old: *const c_char,
    new: *const c_char,
) -> *mut c_char {
    if s.is_null() || old.is_null() || new.is_null() {
        return std::ptr::null_mut();
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    let c_old = std::ffi::CStr::from_ptr(old);
    let c_new = std::ffi::CStr::from_ptr(new);
    if let (Ok(rust_str), Ok(rust_old), Ok(rust_new)) =
        (c_str.to_str(), c_old.to_str(), c_new.to_str())
    {
        let trimmed = rust_str.trim_matches('\'');
        let old_trimmed = rust_old.trim_matches('\'');
        let new_trimmed = rust_new.trim_matches('\'');
        let result = format!("'{}'", trimmed.replace(old_trimmed, new_trimmed));
        return alloc_rc_string(&result);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_starts_with(s: *const c_char, prefix: *const c_char) -> i8 {
    if s.is_null() || prefix.is_null() {
        return 0;
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    let c_prefix = std::ffi::CStr::from_ptr(prefix);
    if let (Ok(rust_str), Ok(rust_prefix)) = (c_str.to_str(), c_prefix.to_str()) {
        let trimmed = rust_str.trim_matches('\'');
        let prefix_trimmed = rust_prefix.trim_matches('\'');
        return if trimmed.starts_with(prefix_trimmed) {
            1
        } else {
            0
        };
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_ends_with(s: *const c_char, suffix: *const c_char) -> i8 {
    if s.is_null() || suffix.is_null() {
        return 0;
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    let c_suffix = std::ffi::CStr::from_ptr(suffix);
    if let (Ok(rust_str), Ok(rust_suffix)) = (c_str.to_str(), c_suffix.to_str()) {
        let trimmed = rust_str.trim_matches('\'');
        let suffix_trimmed = rust_suffix.trim_matches('\'');
        return if trimmed.ends_with(suffix_trimmed) {
            1
        } else {
            0
        };
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn lift_str_is_empty(s: *const c_char) -> i8 {
    if s.is_null() {
        return 1;
    }
    let c_str = std::ffi::CStr::from_ptr(s);
    if let Ok(rust_str) = c_str.to_str() {
        let trimmed = rust_str.trim_matches('\'');
        return if trimmed.is_empty() { 1 } else { 0 };
    }
    1
}
