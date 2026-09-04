//! Refcounted strings, immortal literal pool, basic string ops, and string methods.
//!
//! Memory layout: `[refcount: i64][len: i64][bytes...][NUL]`. The pointer
//! handed to JIT code points at the first byte of `bytes`, so callers keep
//! seeing a `*const c_char`; the 16-byte header sits just before it. `len` is
//! the byte length (not counting the NUL), so frees and byte-length queries
//! never scan the string. Content is always valid UTF-8 and is stored without
//! the surrounding quotes of the source literal; only output adds quotes.
//!
//! Immortal strings (literals) live in a thread-local pool and are marked with
//! `refcount = i64::MIN`; retain/release are no-ops for them, so the most
//! common kind of string has zero refcount overhead at runtime.
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`. Every string pointer
//! passed to a function here (other than the raw inputs of `lift_str_literal`
//! and `lift_str_new`) must carry the header described above.
#![warn(unsafe_op_in_unsafe_fn)]

use std::alloc::{self, Layout};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::raw::c_char;

use super::lists::{new_list, LiftList};
use super::{char_substring, runtime_error, REFCOUNT_UNDERFLOW, TYPE_STR};

/// Sentinel refcount value marking an immortal (never-freed) string.
const IMMORTAL_REFCOUNT: i64 = i64::MIN;

/// Header that precedes the bytes of every Lift string.
#[repr(C)]
struct StrHeader {
    refcount: i64,
    len: i64,
}

const HEADER_SIZE: usize = std::mem::size_of::<StrHeader>();

thread_local! {
    static STRING_POOL: RefCell<HashMap<Vec<u8>, *mut c_char>> = RefCell::new(HashMap::new());
}

// ----- Allocation ------------------------------------------------------------

fn layout_for(len: usize) -> Layout {
    match len
        .checked_add(HEADER_SIZE + 1)
        .and_then(|total| Layout::from_size_align(total, 8).ok())
    {
        Some(layout) => layout,
        None => runtime_error("string too large to allocate"),
    }
}

/// Allocate a string of `len` bytes with the given refcount and return the
/// data pointer. The header and NUL terminator are written; the caller fills
/// the `len` bytes (which must be valid UTF-8 when it is done).
fn alloc_raw(len: usize, refcount: i64) -> *mut u8 {
    let layout = layout_for(len);
    // SAFETY: the layout has non-zero size (header + NUL); the writes stay
    // inside the fresh allocation.
    unsafe {
        let raw = alloc::alloc(layout);
        if raw.is_null() {
            alloc::handle_alloc_error(layout);
        }
        (raw as *mut StrHeader).write(StrHeader {
            refcount,
            len: len as i64,
        });
        let data = raw.add(HEADER_SIZE);
        *data.add(len) = 0;
        data
    }
}

/// Allocate a refcounted (refcount = 1) string holding the concatenation of
/// `parts`, written directly into one allocation.
pub(crate) fn alloc_from_parts(parts: &[&str]) -> *mut c_char {
    let len = parts.iter().map(|p| p.len()).sum();
    let data = alloc_raw(len, 1);
    let mut offset = 0;
    for part in parts {
        // SAFETY: the parts total `len` bytes, which fit in the allocation.
        unsafe {
            std::ptr::copy_nonoverlapping(part.as_ptr(), data.add(offset), part.len());
        }
        offset += part.len();
    }
    data as *mut c_char
}

/// Allocate a refcounted string with the given content.
pub(crate) fn alloc_rc_string(s: &str) -> *mut c_char {
    alloc_from_parts(&[s])
}

/// Pointer to the header of a Lift string.
///
/// # Safety
/// `ptr` must be non-null and point at the data bytes of a live Lift string.
unsafe fn header(ptr: *const c_char) -> *mut StrHeader {
    // SAFETY: the header immediately precedes the data bytes (contract).
    unsafe { (ptr as *mut u8).sub(HEADER_SIZE) as *mut StrHeader }
}

/// Free a Lift string allocation (regardless of its refcount).
///
/// # Safety
/// `ptr` must be a live Lift string that is not used afterwards.
unsafe fn free_string(ptr: *mut c_char) {
    // SAFETY: `ptr` was produced by `alloc_raw` with the layout recomputed here.
    unsafe {
        let len = (*header(ptr)).len as usize;
        alloc::dealloc((ptr as *mut u8).sub(HEADER_SIZE), layout_for(len));
    }
}

/// Byte length of a Lift string, read from the header (O(1)).
///
/// # Safety
/// `ptr` must be a live Lift string.
pub(crate) unsafe fn str_byte_len(ptr: *const c_char) -> usize {
    if ptr.is_null() {
        runtime_error("internal error: null string");
    }
    // SAFETY: non-null Lift string (contract).
    unsafe { (*header(ptr)).len as usize }
}

/// Borrow the content of a Lift string. A null pointer is an internal error.
///
/// # Safety
/// `ptr` must be null or a live Lift string that outlives the returned `&str`.
pub(crate) unsafe fn str_view<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        runtime_error("internal error: null string");
    }
    // SAFETY: the header holds the byte length and the bytes are valid UTF-8
    // because every string is built from `&str` content (contract).
    unsafe {
        let len = (*header(ptr)).len as usize;
        let bytes = std::slice::from_raw_parts(ptr as *const u8, len);
        debug_assert!(std::str::from_utf8(bytes).is_ok());
        std::str::from_utf8_unchecked(bytes)
    }
}

/// Read the raw NUL-terminated UTF-8 input that codegen hands to
/// `lift_str_literal` / `lift_str_new`.
///
/// # Safety
/// `ptr` must be null or point at a NUL-terminated byte string.
unsafe fn raw_input<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        runtime_error("internal error: null string literal");
    }
    // SAFETY: NUL-terminated per the contract.
    let bytes = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_bytes();
    match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => runtime_error("internal error: string literal is not valid UTF-8"),
    }
}

// ----- Refcounting -----------------------------------------------------------

/// Increment the refcount of a string (no-op for null and immortal strings).
///
/// # Safety
/// `ptr` must be null or a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_retain(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: non-null Lift string (contract).
    unsafe {
        let rc = &mut (*header(ptr)).refcount;
        if *rc != IMMORTAL_REFCOUNT {
            *rc += 1;
        }
    }
}

/// Decrement the refcount of a string, freeing it when the count reaches
/// zero (no-op for null and immortal strings). A count that is already zero
/// or negative is an internal error.
///
/// # Safety
/// `ptr` must be null or a live Lift string; after the final release it must
/// not be used again.
#[no_mangle]
pub unsafe extern "C" fn lift_str_release(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: non-null Lift string (contract).
    unsafe {
        let rc = &mut (*header(ptr)).refcount;
        match *rc {
            IMMORTAL_REFCOUNT => {}
            1 => free_string(ptr),
            n if n > 1 => *rc = n - 1,
            _ => runtime_error(REFCOUNT_UNDERFLOW),
        }
    }
}

/// Create or retrieve an immortal string literal from the pool.
/// Identical literals share the same allocation. Retain/release are no-ops.
/// The hot path (a literal seen before) does no allocation.
///
/// # Safety
/// `ptr` must point at a NUL-terminated UTF-8 byte string (the bare literal
/// content, without quotes).
#[no_mangle]
pub unsafe extern "C" fn lift_str_literal(ptr: *const c_char) -> *mut c_char {
    // SAFETY: NUL-terminated input (contract).
    let s = unsafe { raw_input(ptr) };
    STRING_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        // Hot path: lookup by &[u8] slice — Vec<u8> implements Borrow<[u8]>
        if let Some(&existing) = pool.get(s.as_bytes()) {
            return existing;
        }
        // Cold path: first occurrence — allocate the immortal string
        let data = alloc_raw(s.len(), IMMORTAL_REFCOUNT);
        // SAFETY: `s.len()` bytes fit in the allocation.
        unsafe {
            std::ptr::copy_nonoverlapping(s.as_ptr(), data, s.len());
        }
        let result = data as *mut c_char;
        pool.insert(s.as_bytes().to_vec(), result);
        result
    })
}

/// Free all immortal string literals. Call after JIT execution is complete.
///
/// # Safety
/// No pooled literal may be used after this call.
#[no_mangle]
pub unsafe extern "C" fn lift_str_pool_cleanup() {
    STRING_POOL.with(|pool| {
        for (_key, ptr) in pool.borrow_mut().drain() {
            // SAFETY: every pooled pointer is a live immortal string.
            unsafe { free_string(ptr) };
        }
    });
}

// ----- Basic string ops --------------------------------------------------------

/// Copy a raw NUL-terminated UTF-8 byte string into a new refcounted string.
///
/// # Safety
/// `ptr` must point at a NUL-terminated UTF-8 byte string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_new(ptr: *const c_char) -> *mut c_char {
    // SAFETY: NUL-terminated input (contract).
    alloc_rc_string(unsafe { raw_input(ptr) })
}

/// Concatenate two strings into a new refcounted string.
///
/// # Safety
/// Both arguments must be live Lift strings.
#[no_mangle]
pub unsafe extern "C" fn lift_str_concat(s1: *const c_char, s2: *const c_char) -> *mut c_char {
    // SAFETY: live Lift strings (contract).
    unsafe { alloc_from_parts(&[str_view(s1), str_view(s2)]) }
}

/// Number of characters (Unicode scalar values) in the string. This is what
/// Lift's `len()` returns; the byte length is `str_byte_len`.
///
/// # Safety
/// `ptr` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_len(ptr: *const c_char) -> i64 {
    // SAFETY: live Lift string (contract).
    unsafe { str_view(ptr) }.chars().count() as i64
}

/// Alias of [`lift_str_release`].
///
/// # Safety
/// As for `lift_str_release`.
#[no_mangle]
pub unsafe extern "C" fn lift_str_free(ptr: *mut c_char) {
    // SAFETY: forwarded contract.
    unsafe { lift_str_release(ptr) }
}

/// Content equality. Two nulls are equal; a null never equals a string.
///
/// # Safety
/// Each argument must be null or a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_eq(s1: *const c_char, s2: *const c_char) -> i8 {
    if s1.is_null() || s2.is_null() {
        return i8::from(s1.is_null() && s2.is_null());
    }
    // SAFETY: live Lift strings (contract).
    let equal = unsafe { str_view(s1) == str_view(s2) };
    i8::from(equal)
}

// ----- Test helpers ----------------------------------------------------------

/// Create a Lift string from a Rust string (for testing).
///
/// # Safety
/// Always safe to call; the result must be freed with `free_lift_string`.
#[allow(dead_code)]
pub unsafe fn make_lift_string(s: &str) -> *mut c_char {
    alloc_rc_string(s)
}

/// Free a Lift string (for testing).
///
/// # Safety
/// As for `lift_str_release`.
#[allow(dead_code)]
pub unsafe fn free_lift_string(ptr: *mut c_char) {
    // SAFETY: forwarded contract.
    unsafe { lift_str_release(ptr) }
}

// ----- String methods --------------------------------------------------------

/// Unicode uppercase of the string.
///
/// # Safety
/// `s` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_upper(s: *const c_char) -> *mut c_char {
    // SAFETY: live Lift string (contract).
    alloc_rc_string(&unsafe { str_view(s) }.to_uppercase())
}

/// Unicode lowercase of the string.
///
/// # Safety
/// `s` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_lower(s: *const c_char) -> *mut c_char {
    // SAFETY: live Lift string (contract).
    alloc_rc_string(&unsafe { str_view(s) }.to_lowercase())
}

/// Characters `start..end` of the string. Indices are character indices and
/// must satisfy `0 <= start <= end <= len`; anything else is a runtime error.
///
/// # Safety
/// `s` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_substring(s: *const c_char, start: i64, end: i64) -> *mut c_char {
    // SAFETY: live Lift string (contract).
    match char_substring(unsafe { str_view(s) }, start, end) {
        Ok(sub) => alloc_rc_string(sub),
        Err(msg) => runtime_error(&msg),
    }
}

/// Whether `needle` occurs in `s`.
///
/// # Safety
/// Both arguments must be live Lift strings.
#[no_mangle]
pub unsafe extern "C" fn lift_str_contains(s: *const c_char, needle: *const c_char) -> i8 {
    // SAFETY: live Lift strings (contract).
    i8::from(unsafe { str_view(s).contains(str_view(needle)) })
}

/// The string with leading and trailing whitespace removed.
///
/// # Safety
/// `s` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_trim(s: *const c_char) -> *mut c_char {
    // SAFETY: live Lift string (contract).
    alloc_rc_string(unsafe { str_view(s) }.trim())
}

/// Split `s` on `delimiter` into a new `List of Str`. An empty delimiter is a
/// runtime error.
///
/// # Safety
/// Both arguments must be live Lift strings.
#[no_mangle]
pub unsafe extern "C" fn lift_str_split(
    s: *const c_char,
    delimiter: *const c_char,
) -> *mut LiftList {
    // SAFETY: live Lift strings (contract).
    let (text, delim) = unsafe { (str_view(s), str_view(delimiter)) };
    if delim.is_empty() {
        runtime_error("split() delimiter must not be empty");
    }
    let parts: Vec<i64> = text
        .split(delim)
        .map(|part| alloc_rc_string(part) as i64)
        .collect();
    new_list(parts, TYPE_STR)
}

/// `s` with every occurrence of `old` replaced by `new`, written directly
/// into one allocation.
///
/// # Safety
/// All arguments must be live Lift strings.
#[no_mangle]
pub unsafe extern "C" fn lift_str_replace(
    s: *const c_char,
    old: *const c_char,
    new: *const c_char,
) -> *mut c_char {
    // SAFETY: live Lift strings (contract).
    let (text, old, new) = unsafe { (str_view(s), str_view(old), str_view(new)) };
    if old.is_empty() {
        // Rust's empty-pattern semantics (insert `new` around every char)
        // are what the interpreter uses too; keep them via `str::replace`.
        return alloc_rc_string(&text.replace(old, new));
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut last = 0;
    for (at, matched) in text.match_indices(old) {
        parts.push(&text[last..at]);
        parts.push(new);
        last = at + matched.len();
    }
    parts.push(&text[last..]);
    alloc_from_parts(&parts)
}

/// Whether `s` starts with `prefix`.
///
/// # Safety
/// Both arguments must be live Lift strings.
#[no_mangle]
pub unsafe extern "C" fn lift_str_starts_with(s: *const c_char, prefix: *const c_char) -> i8 {
    // SAFETY: live Lift strings (contract).
    i8::from(unsafe { str_view(s).starts_with(str_view(prefix)) })
}

/// Whether `s` ends with `suffix`.
///
/// # Safety
/// Both arguments must be live Lift strings.
#[no_mangle]
pub unsafe extern "C" fn lift_str_ends_with(s: *const c_char, suffix: *const c_char) -> i8 {
    // SAFETY: live Lift strings (contract).
    i8::from(unsafe { str_view(s).ends_with(str_view(suffix)) })
}

/// Whether the string has no characters (a header read).
///
/// # Safety
/// `s` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_str_is_empty(s: *const c_char) -> i8 {
    // SAFETY: live Lift string (contract).
    i8::from(unsafe { str_byte_len(s) } == 0)
}
