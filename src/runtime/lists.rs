//! LiftList — runtime representation of Lift lists, plus the methods exposed
//! to compiled code (first/last/contains/slice/reverse/join/is_empty) and
//! structural equality.
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`: every `LiftList`
//! pointer must be null or live, and heap-typed elements must be live values
//! of the list's element type.
#![warn(unsafe_op_in_unsafe_fn)]

use std::os::raw::c_char;

use super::strings::{alloc_from_parts, str_view};
use super::{
    checked_range, is_heap_type_tag, release_heap_value, retain_heap_value, runtime_error,
    values_equal, REFCOUNT_UNDERFLOW, TYPE_STR,
};

/// Runtime representation of a list.
#[repr(C)]
pub struct LiftList {
    pub refcount: i64,
    pub elements: Vec<i64>,
    pub elem_type: i8, // Type tag for elements (TYPE_INT, TYPE_STR, etc.)
}

/// Move `elements` into a fresh list with refcount 1 and return it.
pub(crate) fn new_list(elements: Vec<i64>, elem_type: i8) -> *mut LiftList {
    Box::into_raw(Box::new(LiftList {
        refcount: 1,
        elements,
        elem_type,
    }))
}

/// Borrow a list; null is an internal error.
///
/// # Safety
/// `list` must be null or a live list that outlives the returned reference.
unsafe fn list_ref<'a>(list: *const LiftList) -> &'a LiftList {
    if list.is_null() {
        runtime_error("internal error: null list");
    }
    // SAFETY: non-null live list (contract).
    unsafe { &*list }
}

/// Copy `elements` into a new list, retaining heap elements so the new list
/// owns a reference to each.
///
/// # Safety
/// Heap elements must be live values of type `elem_type`.
unsafe fn new_list_sharing(elements: Vec<i64>, elem_type: i8) -> *mut LiftList {
    if is_heap_type_tag(elem_type) {
        for &val in &elements {
            // SAFETY: live element (contract).
            unsafe { retain_heap_value(val, elem_type) };
        }
    }
    new_list(elements, elem_type)
}

/// Create a new list with given capacity and element type.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_list_new(capacity: i64, elem_type: i8) -> *mut LiftList {
    let cap = capacity.max(0) as usize;
    new_list(Vec::with_capacity(cap), elem_type)
}

/// # Safety
/// `list` and `item` are live; the result shares borrowed elements.
pub unsafe extern "C" fn lift_list_append(list: *const LiftList, item: i64) -> *mut LiftList {
    let l = unsafe { list_ref(list) };
    let mut elements = l.elements.clone();
    elements.push(item);
    unsafe { new_list_sharing(elements, l.elem_type) }
}
/// # Safety
/// Both lists are live and have the same element type.
pub unsafe extern "C" fn lift_list_concat(a: *const LiftList, b: *const LiftList) -> *mut LiftList {
    let (a, b) = unsafe { (list_ref(a), list_ref(b)) };
    let mut elements = a.elements.clone();
    elements.extend_from_slice(&b.elements);
    unsafe { new_list_sharing(elements, a.elem_type) }
}
/// # Safety
/// `list` and `item` are live. The index is bounds checked.
pub unsafe extern "C" fn lift_list_updated(
    list: *const LiftList,
    index: i64,
    item: i64,
) -> *mut LiftList {
    let l = unsafe { list_ref(list) };
    if index < 0 || index as usize >= l.elements.len() {
        runtime_error(&format!(
            "Index {index} out of bounds for list of length {}",
            l.elements.len()
        ));
    }
    let mut elements = l.elements.clone();
    elements[index as usize] = item;
    unsafe { new_list_sharing(elements, l.elem_type) }
}

/// Store `value` at `index`. Codegen fills list literals in order, so
/// `index == len` appends; `index < len` overwrites (releasing a heap element
/// that was there); anything else is an internal error.
///
/// # Safety
/// `list` must be a live list; a heap `value` must be a live element whose
/// reference the list takes over.
#[no_mangle]
pub unsafe extern "C" fn lift_list_set(list: *mut LiftList, index: i64, value: i64) {
    if list.is_null() {
        runtime_error("internal error: null list");
    }
    // SAFETY: non-null live list (contract).
    let list_ref = unsafe { &mut *list };
    let len = list_ref.elements.len();
    match usize::try_from(index) {
        Ok(idx) if idx == len => list_ref.elements.push(value),
        Ok(idx) if idx < len => {
            let old = std::mem::replace(&mut list_ref.elements[idx], value);
            if is_heap_type_tag(list_ref.elem_type) {
                // SAFETY: the overwritten element was a live value owned by the list.
                unsafe { release_heap_value(old, list_ref.elem_type) };
            }
        }
        _ => runtime_error(&format!(
            "internal error: list index {index} out of sequence for list of length {len}"
        )),
    }
}

/// The element at `index`, retained so the caller owns a reference. An index
/// outside `0..len` is a runtime error.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_get(list: *const LiftList, index: i64) -> i64 {
    // SAFETY: live list (contract).
    let list_ref = unsafe { list_ref(list) };
    let val = match usize::try_from(index)
        .ok()
        .and_then(|idx| list_ref.elements.get(idx))
    {
        Some(&val) => val,
        None => runtime_error(&format!(
            "Index {} out of bounds for list of length {}",
            index,
            list_ref.elements.len()
        )),
    };
    if is_heap_type_tag(list_ref.elem_type) {
        // SAFETY: live element (contract).
        unsafe { retain_heap_value(val, list_ref.elem_type) };
    }
    val
}

/// Number of elements.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_len(list: *const LiftList) -> i64 {
    // SAFETY: live list (contract).
    unsafe { list_ref(list) }.elements.len() as i64
}

/// Alias of [`lift_list_release`].
///
/// # Safety
/// As for `lift_list_release`.
#[no_mangle]
pub unsafe extern "C" fn lift_list_free(list: *mut LiftList) {
    // SAFETY: forwarded contract.
    unsafe { lift_list_release(list) }
}

/// Increment the refcount (no-op for null).
///
/// # Safety
/// `list` must be null or a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_retain(list: *mut LiftList) {
    if list.is_null() {
        return;
    }
    // SAFETY: non-null live list (contract).
    unsafe { (*list).refcount += 1 };
}

/// Decrement the refcount, releasing the elements and freeing the list when
/// it reaches zero (no-op for null). A count already at zero or below is an
/// internal error.
///
/// # Safety
/// `list` must be null or a live list; after the final release it must not
/// be used again.
#[no_mangle]
pub unsafe extern "C" fn lift_list_release(list: *mut LiftList) {
    if list.is_null() {
        return;
    }
    // SAFETY: non-null live list (contract).
    unsafe {
        match (*list).refcount {
            1 => {
                let owned = Box::from_raw(list);
                if is_heap_type_tag(owned.elem_type) {
                    for &val in &owned.elements {
                        release_heap_value(val, owned.elem_type);
                    }
                }
            }
            n if n > 1 => (*list).refcount = n - 1,
            _ => runtime_error(REFCOUNT_UNDERFLOW),
        }
    }
}

// ----- List methods ----------------------------------------------------------

/// First element (retained). Empty list is a runtime error.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_first(list: *const LiftList) -> i64 {
    // SAFETY: live list (contract).
    let list_ref = unsafe { list_ref(list) };
    let val = match list_ref.elements.first() {
        Some(&val) => val,
        None => runtime_error("first() called on empty list"),
    };
    if is_heap_type_tag(list_ref.elem_type) {
        // SAFETY: live element (contract).
        unsafe { retain_heap_value(val, list_ref.elem_type) };
    }
    val
}

/// Last element (retained). Empty list is a runtime error.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_last(list: *const LiftList) -> i64 {
    // SAFETY: live list (contract).
    let list_ref = unsafe { list_ref(list) };
    let val = match list_ref.elements.last() {
        Some(&val) => val,
        None => runtime_error("last() called on empty list"),
    };
    if is_heap_type_tag(list_ref.elem_type) {
        // SAFETY: live element (contract).
        unsafe { retain_heap_value(val, list_ref.elem_type) };
    }
    val
}

/// Whether the list contains `item`, by structural equality (floats with
/// IEEE `==`, strings by content, nested collections element-wise).
///
/// # Safety
/// `list` must be a live list and `item` a value of its element type.
#[no_mangle]
pub unsafe extern "C" fn lift_list_contains(list: *const LiftList, item: i64) -> i8 {
    // SAFETY: live list and element (contract).
    let list_ref = unsafe { list_ref(list) };
    let tag = list_ref.elem_type;
    let found = list_ref
        .elements
        .iter()
        // SAFETY: live elements of type `tag` (contract).
        .any(|&elem| unsafe { values_equal(elem, tag, item, tag) });
    i8::from(found)
}

/// Elements `start..end` as a new list. Indices must satisfy
/// `0 <= start <= end <= len`; anything else is a runtime error.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_slice(
    list: *const LiftList,
    start: i64,
    end: i64,
) -> *mut LiftList {
    // SAFETY: live list (contract).
    let list_ref = unsafe { list_ref(list) };
    let (start, end) = match checked_range("slice", start, end, list_ref.elements.len()) {
        Ok(range) => range,
        Err(msg) => runtime_error(&msg),
    };
    // SAFETY: live elements (contract).
    unsafe { new_list_sharing(list_ref.elements[start..end].to_vec(), list_ref.elem_type) }
}

/// The elements in reverse order as a new list.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_reverse(list: *const LiftList) -> *mut LiftList {
    // SAFETY: live list (contract).
    let list_ref = unsafe { list_ref(list) };
    let mut reversed = list_ref.elements.clone();
    reversed.reverse();
    // SAFETY: live elements (contract).
    unsafe { new_list_sharing(reversed, list_ref.elem_type) }
}

/// Join a `List of Str` with `separator` into one string. Calling it on a
/// list of any other type is a runtime error.
///
/// # Safety
/// `list` must be a live list and `separator` a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_list_join(
    list: *const LiftList,
    separator: *const c_char,
) -> *mut c_char {
    // SAFETY: live list and string (contract).
    let (list_ref, sep) = unsafe { (list_ref(list), str_view(separator)) };
    if list_ref.elem_type != TYPE_STR {
        runtime_error("join() can only be called on lists of strings");
    }
    let mut parts: Vec<&str> = Vec::with_capacity(list_ref.elements.len() * 2);
    for (i, &elem) in list_ref.elements.iter().enumerate() {
        if i > 0 {
            parts.push(sep);
        }
        // SAFETY: elements of a `List of Str` are live Lift strings.
        parts.push(unsafe { str_view(elem as *const c_char) });
    }
    alloc_from_parts(&parts)
}

/// Whether the list has no elements.
///
/// # Safety
/// `list` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_is_empty(list: *const LiftList) -> i8 {
    // SAFETY: live list (contract).
    i8::from(unsafe { list_ref(list) }.elements.is_empty())
}

/// Structural equality: same element type, same length, and every pair of
/// elements equal under [`values_equal`]. Two nulls are equal.
///
/// # Safety
/// Each argument must be null or a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_list_eq(a: *const LiftList, b: *const LiftList) -> i8 {
    if a.is_null() || b.is_null() {
        return i8::from(a.is_null() && b.is_null());
    }
    // SAFETY: non-null live lists (contract).
    let (l1, l2) = unsafe { (&*a, &*b) };
    let equal = l1.elem_type == l2.elem_type
        && l1.elements.len() == l2.elements.len()
        && l1
            .elements
            .iter()
            .zip(&l2.elements)
            // SAFETY: live elements of the shared element type (contract).
            .all(|(&x, &y)| unsafe { values_equal(x, l1.elem_type, y, l2.elem_type) });
    i8::from(equal)
}
