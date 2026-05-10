// LiftList — runtime representation of Lift lists, plus the methods exposed
// to compiled code (first/last/contains/slice/reverse/join/is_empty).

use std::os::raw::c_char;

use super::strings::{alloc_rc_string, lift_str_eq};
use super::{
    is_heap_type_tag, release_heap_value, retain_heap_value, TYPE_FLT, TYPE_STR,
};

/// Runtime representation of a list.
#[repr(C)]
pub struct LiftList {
    pub refcount: i64,
    pub elements: Vec<i64>,
    pub elem_type: i8, // Type tag for elements (TYPE_INT, TYPE_STR, etc.)
}

/// Create a new list with given capacity and element type.
#[no_mangle]
pub unsafe extern "C" fn lift_list_new(capacity: i64, elem_type: i8) -> *mut LiftList {
    let cap = capacity.max(0) as usize;
    let list = Box::new(LiftList {
        refcount: 1,
        elements: Vec::with_capacity(cap),
        elem_type,
    });
    Box::into_raw(list)
}

/// Set an element in the list at given index.
#[no_mangle]
pub unsafe extern "C" fn lift_list_set(list: *mut LiftList, index: i64, value: i64) {
    if list.is_null() || index < 0 {
        return;
    }
    let list_ref = &mut *list;
    let idx = index as usize;
    // Resize if needed
    if idx >= list_ref.elements.len() {
        list_ref.elements.resize(idx + 1, 0);
    }
    list_ref.elements[idx] = value;
}

/// Get an element from the list at given index.
#[no_mangle]
pub unsafe extern "C" fn lift_list_get(list: *const LiftList, index: i64) -> i64 {
    if list.is_null() || index < 0 {
        return 0;
    }
    let list_ref = &*list;
    let idx = index as usize;
    if idx < list_ref.elements.len() {
        let val = list_ref.elements[idx];
        // Retain heap elements so the caller owns a reference
        if is_heap_type_tag(list_ref.elem_type) {
            retain_heap_value(val, list_ref.elem_type);
        }
        val
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_len(list: *const LiftList) -> i64 {
    if list.is_null() {
        return 0;
    }
    let list_ref = &*list;
    list_ref.elements.len() as i64
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_free(list: *mut LiftList) {
    lift_list_release(list);
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_retain(list: *mut LiftList) {
    if list.is_null() {
        return;
    }
    (*list).refcount += 1;
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_release(list: *mut LiftList) {
    if list.is_null() {
        return;
    }
    (*list).refcount -= 1;
    if (*list).refcount <= 0 {
        // Release heap-typed elements before dropping the list
        if is_heap_type_tag((*list).elem_type) {
            let elem_type = (*list).elem_type;
            for &val in &(*list).elements {
                release_heap_value(val, elem_type);
            }
        }
        let _ = Box::from_raw(list);
    }
}

// ----- List methods ----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn lift_list_first(list: *const LiftList) -> i64 {
    if list.is_null() {
        return 0;
    }
    let list_ref = &*list;
    if list_ref.elements.is_empty() {
        super::runtime_error("first() called on empty list");
    }
    let val = list_ref.elements[0];
    // Retain heap elements so the caller owns a reference
    if is_heap_type_tag(list_ref.elem_type) {
        retain_heap_value(val, list_ref.elem_type);
    }
    val
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_last(list: *const LiftList) -> i64 {
    if list.is_null() {
        return 0;
    }
    let list_ref = &*list;
    if list_ref.elements.is_empty() {
        super::runtime_error("last() called on empty list");
    }
    let val = list_ref.elements[list_ref.elements.len() - 1];
    // Retain heap elements so the caller owns a reference
    if is_heap_type_tag(list_ref.elem_type) {
        retain_heap_value(val, list_ref.elem_type);
    }
    val
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_contains(list: *const LiftList, item: i64) -> i8 {
    if list.is_null() {
        return 0;
    }
    let list_ref = &*list;
    // For strings, compare content not pointer addresses
    if list_ref.elem_type == TYPE_STR {
        let needle_ptr = item as *const c_char;
        if needle_ptr.is_null() {
            return 0;
        }
        for &elem in &list_ref.elements {
            if lift_str_eq(elem as *const c_char, needle_ptr) != 0 {
                return 1;
            }
        }
        0
    } else if list_ref.elem_type == TYPE_FLT {
        // For floats, compare bit patterns (i64 values are bitcast f64)
        if list_ref.elements.contains(&item) {
            1
        } else {
            0
        }
    } else {
        // For Int, Bool, and pointer types (List, Map, etc.), direct comparison
        if list_ref.elements.contains(&item) {
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_slice(
    list: *const LiftList,
    start: i64,
    end: i64,
) -> *mut LiftList {
    if list.is_null() {
        return std::ptr::null_mut();
    }
    let list_ref = &*list;
    let start_idx = start.max(0) as usize;
    let end_idx = end.min(list_ref.elements.len() as i64) as usize;

    let sliced: Vec<i64> = if start_idx <= end_idx {
        list_ref.elements[start_idx..end_idx].to_vec()
    } else {
        Vec::new()
    };

    // Retain heap-typed elements so the new list owns references
    if is_heap_type_tag(list_ref.elem_type) {
        for &val in &sliced {
            retain_heap_value(val, list_ref.elem_type);
        }
    }

    let new_list = Box::new(LiftList {
        refcount: 1,
        elements: sliced,
        elem_type: list_ref.elem_type,
    });
    Box::into_raw(new_list)
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_reverse(list: *const LiftList) -> *mut LiftList {
    if list.is_null() {
        return std::ptr::null_mut();
    }
    let list_ref = &*list;
    let mut reversed = list_ref.elements.clone();
    reversed.reverse();

    // Retain heap-typed elements so the new list owns references
    if is_heap_type_tag(list_ref.elem_type) {
        for &val in &reversed {
            retain_heap_value(val, list_ref.elem_type);
        }
    }

    let new_list = Box::new(LiftList {
        refcount: 1,
        elements: reversed,
        elem_type: list_ref.elem_type,
    });
    Box::into_raw(new_list)
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_join(
    list: *const LiftList,
    separator: *const c_char,
) -> *mut c_char {
    if list.is_null() || separator.is_null() {
        return std::ptr::null_mut();
    }
    let list_ref = &*list;
    let c_sep = std::ffi::CStr::from_ptr(separator);
    if let Ok(rust_sep) = c_sep.to_str() {
        let sep_trimmed = rust_sep.trim_matches('\'');

        // Convert i64 elements (which are string pointers) to strings
        let strings: Vec<String> = list_ref
            .elements
            .iter()
            .map(|&elem| {
                let str_ptr = elem as *const c_char;
                if !str_ptr.is_null() {
                    if let Ok(c_str) = std::ffi::CStr::from_ptr(str_ptr).to_str() {
                        c_str.trim_matches('\'').to_string()
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                }
            })
            .collect();

        let joined = strings.join(sep_trimmed);
        let result = format!("'{}'", joined);
        return alloc_rc_string(&result);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_list_is_empty(list: *const LiftList) -> i8 {
    if list.is_null() {
        return 1;
    }
    let list_ref = &*list;
    if list_ref.elements.is_empty() {
        1
    } else {
        0
    }
}
