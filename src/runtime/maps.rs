// LiftMap — runtime representation of Lift maps with type-tagged keys/values.
// MapKey holds the actual key content (not pointer addresses) so that
// equality and hashing behave correctly across allocation churn.

use std::collections::HashMap;
use std::os::raw::c_char;

use super::lists::LiftList;
use super::strings::alloc_rc_string;
use super::{
    is_heap_type_tag, release_heap_value, retain_heap_value, TYPE_BOOL, TYPE_INT, TYPE_STR,
};

/// Map key that properly handles different types with correct equality/hashing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MapKey {
    Int(i64),
    Bool(bool),
    Str(String), // Actual string content, not pointer address
}

impl MapKey {
    /// Convert an i64 (from FFI) to a MapKey based on type tag.
    pub(crate) unsafe fn from_i64(val: i64, type_tag: i8) -> Option<Self> {
        match type_tag {
            TYPE_INT => Some(MapKey::Int(val)),
            TYPE_BOOL => Some(MapKey::Bool(val != 0)),
            TYPE_STR => {
                let ptr = val as *const c_char;
                if ptr.is_null() {
                    return None;
                }
                let c_str = std::ffi::CStr::from_ptr(ptr);
                if let Ok(s) = c_str.to_str() {
                    Some(MapKey::Str(s.to_string()))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Convert MapKey back to i64 for FFI (used when iterating keys).
    pub(crate) fn to_i64(&self) -> i64 {
        match self {
            MapKey::Int(v) => *v,
            MapKey::Bool(b) => {
                if *b {
                    1
                } else {
                    0
                }
            }
            MapKey::Str(s) => {
                // Allocate a refcounted string for the key
                unsafe { alloc_rc_string(s) as i64 }
            }
        }
    }
}

/// Runtime representation of a map.
#[repr(C)]
pub struct LiftMap {
    pub refcount: i64,
    pub entries: HashMap<MapKey, i64>,
    pub key_type: i8,   // Type tag for keys (TYPE_INT, TYPE_STR, etc.)
    pub value_type: i8, // Type tag for values
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_new(capacity: i64, key_type: i8, value_type: i8) -> *mut LiftMap {
    let cap = capacity.max(0) as usize;
    let map = Box::new(LiftMap {
        refcount: 1,
        entries: HashMap::with_capacity(cap),
        key_type,
        value_type,
    });
    Box::into_raw(map)
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_set(map: *mut LiftMap, key: i64, value: i64) {
    if map.is_null() {
        return;
    }
    let map_ref = &mut *map;
    if let Some(map_key) = MapKey::from_i64(key, map_ref.key_type) {
        // Release old heap-typed value if overwriting an existing key
        if is_heap_type_tag(map_ref.value_type) {
            if let Some(&old_val) = map_ref.entries.get(&map_key) {
                release_heap_value(old_val, map_ref.value_type);
            }
        }
        map_ref.entries.insert(map_key, value);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_get(map: *const LiftMap, key: i64) -> i64 {
    if map.is_null() {
        return 0;
    }
    let map_ref = &*map;
    if let Some(map_key) = MapKey::from_i64(key, map_ref.key_type) {
        let val = map_ref.entries.get(&map_key).copied().unwrap_or(0);
        // Retain heap values so the caller owns a reference
        if val != 0 && is_heap_type_tag(map_ref.value_type) {
            retain_heap_value(val, map_ref.value_type);
        }
        val
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_len(map: *const LiftMap) -> i64 {
    if map.is_null() {
        return 0;
    }
    let map_ref = &*map;
    map_ref.entries.len() as i64
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_free(map: *mut LiftMap) {
    lift_map_release(map);
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_retain(map: *mut LiftMap) {
    if map.is_null() {
        return;
    }
    (*map).refcount += 1;
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_release(map: *mut LiftMap) {
    if map.is_null() {
        return;
    }
    (*map).refcount -= 1;
    if (*map).refcount <= 0 {
        // Release heap-typed values before dropping the map
        // (MapKey::Str stores Rust Strings, dropped automatically with the HashMap)
        if is_heap_type_tag((*map).value_type) {
            let value_type = (*map).value_type;
            for &val in (*map).entries.values() {
                release_heap_value(val, value_type);
            }
        }
        let _ = Box::from_raw(map);
    }
}

// ----- Map methods -----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn lift_map_keys(map: *const LiftMap) -> *mut LiftList {
    if map.is_null() {
        return std::ptr::null_mut();
    }
    let map_ref = &*map;
    let mut keys: Vec<&MapKey> = map_ref.entries.keys().collect();
    keys.sort(); // Sort for consistency

    // Convert MapKey back to i64 for FFI
    let key_values: Vec<i64> = keys.iter().map(|k| k.to_i64()).collect();

    let list = Box::new(LiftList {
        refcount: 1,
        elements: key_values,
        elem_type: map_ref.key_type,
    });
    Box::into_raw(list)
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_values(map: *const LiftMap) -> *mut LiftList {
    if map.is_null() {
        return std::ptr::null_mut();
    }
    let map_ref = &*map;
    let mut key_value_pairs: Vec<(&MapKey, &i64)> = map_ref.entries.iter().collect();
    key_value_pairs.sort_by_key(|&(k, _)| k); // Sort by key

    let values: Vec<i64> = key_value_pairs.iter().map(|&(_, v)| *v).collect();

    // Retain heap-typed values so the new list owns references
    if is_heap_type_tag(map_ref.value_type) {
        for &val in &values {
            retain_heap_value(val, map_ref.value_type);
        }
    }

    let list = Box::new(LiftList {
        refcount: 1,
        elements: values,
        elem_type: map_ref.value_type,
    });
    Box::into_raw(list)
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_contains_key(map: *const LiftMap, key: i64) -> i8 {
    if map.is_null() {
        return 0;
    }
    let map_ref = &*map;
    if let Some(map_key) = MapKey::from_i64(key, map_ref.key_type) {
        if map_ref.entries.contains_key(&map_key) {
            1
        } else {
            0
        }
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_map_is_empty(map: *const LiftMap) -> i8 {
    if map.is_null() {
        return 1;
    }
    let map_ref = &*map;
    if map_ref.entries.is_empty() {
        1
    } else {
        0
    }
}
