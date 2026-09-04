// LiftStruct — runtime representation of user-defined struct values.

use std::collections::HashMap;
use std::os::raw::c_char;

use super::lists::LiftList;
use super::maps::LiftMap;
use super::range::LiftRange;
use super::strings::lift_str_eq;
use super::{
    is_heap_type_tag, release_heap_value, retain_heap_value, TYPE_BOOL, TYPE_FLT, TYPE_INT,
    TYPE_LIST, TYPE_MAP, TYPE_RANGE, TYPE_STR, TYPE_STRUCT,
};

/// Field value with type information.
#[derive(Debug, Clone)]
pub struct StructFieldValue {
    pub type_tag: i8,
    pub value: i64,
}

/// Runtime representation of a struct.
#[repr(C)]
pub struct LiftStruct {
    pub refcount: i64,
    pub type_name: String,
    pub fields: HashMap<String, StructFieldValue>,
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_new(
    type_name: *const c_char,
    field_count: i64,
) -> *mut LiftStruct {
    if type_name.is_null() {
        return std::ptr::null_mut();
    }

    let c_str = std::ffi::CStr::from_ptr(type_name);
    if let Ok(name_str) = c_str.to_str() {
        let cap = field_count.max(0) as usize;
        let lift_struct = Box::new(LiftStruct {
            refcount: 1,
            type_name: name_str.to_string(),
            fields: HashMap::with_capacity(cap),
        });
        return Box::into_raw(lift_struct);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_set_field(
    s: *mut LiftStruct,
    field_name: *const c_char,
    type_tag: i8,
    value: i64,
) {
    if s.is_null() || field_name.is_null() {
        return;
    }

    let struct_ref = &mut *s;
    let c_str = std::ffi::CStr::from_ptr(field_name);
    if let Ok(name_str) = c_str.to_str() {
        // Release old heap-typed field value if overwriting
        if let Some(old_field) = struct_ref.fields.get(name_str) {
            if is_heap_type_tag(old_field.type_tag) {
                release_heap_value(old_field.value, old_field.type_tag);
            }
        }
        struct_ref
            .fields
            .insert(name_str.to_string(), StructFieldValue { type_tag, value });
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_get_field(
    s: *const LiftStruct,
    field_name: *const c_char,
) -> i64 {
    if s.is_null() || field_name.is_null() {
        return 0;
    }

    let struct_ref = &*s;
    let c_str = std::ffi::CStr::from_ptr(field_name);
    if let Ok(name_str) = c_str.to_str() {
        if let Some(field_value) = struct_ref.fields.get(name_str) {
            // Retain heap fields so the caller owns a reference
            if is_heap_type_tag(field_value.type_tag) {
                retain_heap_value(field_value.value, field_value.type_tag);
            }
            return field_value.value;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_get_field_type(
    s: *const LiftStruct,
    field_name: *const c_char,
) -> i8 {
    if s.is_null() || field_name.is_null() {
        return -1;
    }

    let struct_ref = &*s;
    let c_str = std::ffi::CStr::from_ptr(field_name);
    if let Ok(name_str) = c_str.to_str() {
        if let Some(field_value) = struct_ref.fields.get(name_str) {
            return field_value.type_tag;
        }
    }
    -1
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_free(s: *mut LiftStruct) {
    lift_struct_release(s);
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_retain(s: *mut LiftStruct) {
    if s.is_null() {
        return;
    }
    (*s).refcount += 1;
}

#[no_mangle]
pub unsafe extern "C" fn lift_struct_release(s: *mut LiftStruct) {
    if s.is_null() {
        return;
    }
    match (*s).refcount {
        1 => {
            // Release heap-typed fields before dropping the struct
            for field in (*s).fields.values() {
                if is_heap_type_tag(field.type_tag) {
                    release_heap_value(field.value, field.type_tag);
                }
            }
            let _ = Box::from_raw(s);
        }
        n if n > 1 => (*s).refcount = n - 1,
        _ => super::runtime_error(super::REFCOUNT_UNDERFLOW),
    }
}

/// Recursively compare two type-tagged values for equality. Public to the
/// crate (not extern) so it can call back into this module's lift_struct_eq
/// without going through the FFI boundary.
unsafe fn compare_values_for_equality(val1: i64, type_tag1: i8, val2: i64, type_tag2: i8) -> bool {
    // Different types are not equal
    if type_tag1 != type_tag2 {
        return false;
    }

    match type_tag1 {
        TYPE_INT => val1 == val2,
        TYPE_FLT => {
            let f1 = f64::from_bits(val1 as u64);
            let f2 = f64::from_bits(val2 as u64);
            f1 == f2
        }
        TYPE_BOOL => val1 == val2,
        TYPE_STR => {
            let ptr1 = val1 as *const c_char;
            let ptr2 = val2 as *const c_char;
            lift_str_eq(ptr1, ptr2) != 0
        }
        TYPE_STRUCT => {
            let s1 = val1 as *const LiftStruct;
            let s2 = val2 as *const LiftStruct;
            lift_struct_eq(s1, s2) != 0
        }
        TYPE_LIST => {
            let list1 = val1 as *const LiftList;
            let list2 = val2 as *const LiftList;
            if list1.is_null() && list2.is_null() {
                return true;
            }
            if list1.is_null() || list2.is_null() {
                return false;
            }
            let l1 = &*list1;
            let l2 = &*list2;
            if l1.elem_type != l2.elem_type || l1.elements.len() != l2.elements.len() {
                return false;
            }
            for i in 0..l1.elements.len() {
                if !compare_values_for_equality(
                    l1.elements[i],
                    l1.elem_type,
                    l2.elements[i],
                    l2.elem_type,
                ) {
                    return false;
                }
            }
            true
        }
        TYPE_MAP => {
            let map1 = val1 as *const LiftMap;
            let map2 = val2 as *const LiftMap;
            if map1.is_null() && map2.is_null() {
                return true;
            }
            if map1.is_null() || map2.is_null() {
                return false;
            }
            let m1 = &*map1;
            let m2 = &*map2;
            if m1.key_type != m2.key_type
                || m1.value_type != m2.value_type
                || m1.entries.len() != m2.entries.len()
            {
                return false;
            }
            for (key, val1) in &m1.entries {
                match m2.entries.get(key) {
                    Some(val2) => {
                        if !compare_values_for_equality(*val1, m1.value_type, *val2, m2.value_type)
                        {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
            true
        }
        TYPE_RANGE => {
            let r1 = val1 as *const LiftRange;
            let r2 = val2 as *const LiftRange;
            if r1.is_null() && r2.is_null() {
                return true;
            }
            if r1.is_null() || r2.is_null() {
                return false;
            }
            // Range fields are crate-private; access via the FFI getters.
            super::range::lift_range_start(r1) == super::range::lift_range_start(r2)
                && super::range::lift_range_end(r1) == super::range::lift_range_end(r2)
        }
        _ => val1 == val2, // Fallback for unknown types
    }
}

/// Compare two structs for structural equality.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_eq(s1: *const LiftStruct, s2: *const LiftStruct) -> i8 {
    if s1.is_null() && s2.is_null() {
        return 1;
    }
    if s1.is_null() || s2.is_null() {
        return 0;
    }

    let struct1 = &*s1;
    let struct2 = &*s2;

    // Check type names match
    if struct1.type_name != struct2.type_name {
        return 0;
    }

    // Check same number of fields
    if struct1.fields.len() != struct2.fields.len() {
        return 0;
    }

    // Check all fields match
    for (field_name, field_value1) in &struct1.fields {
        match struct2.fields.get(field_name) {
            Some(field_value2) => {
                if !compare_values_for_equality(
                    field_value1.value,
                    field_value1.type_tag,
                    field_value2.value,
                    field_value2.type_tag,
                ) {
                    return 0;
                }
            }
            None => return 0, // Field not found in second struct
        }
    }

    1 // All fields match
}
