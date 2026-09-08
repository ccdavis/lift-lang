//! LiftMap — runtime representation of Lift maps with type-tagged keys/values.
//!
//! Entries live in a `BTreeMap` ordered by key value, so `keys()`, `values()`
//! and output are sorted without any separate sort step. `MapKey` holds the
//! actual key content (not pointer addresses) so that equality and ordering
//! behave correctly across allocation churn; lookups with a string key borrow
//! the string's bytes through [`KeyRef`] and never allocate.
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`: every `LiftMap` pointer
//! must be null or live; a key of type `Str` must be a live Lift string;
//! heap-typed values must be live values of the map's value type.
#![warn(unsafe_op_in_unsafe_fn)]

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::os::raw::c_char;

use super::lists::{new_list, LiftList};
use super::strings::{alloc_rc_string, str_view};
use super::{
    is_heap_type_tag, release_heap_value, retain_heap_value, runtime_error, values_equal,
    REFCOUNT_UNDERFLOW, TYPE_BOOL, TYPE_INT, TYPE_STR,
};

/// Owned map key. Equality and ordering go through [`KeyRef`] so they agree
/// exactly with the borrowed form used for lookups.
#[derive(Debug, Clone)]
pub enum MapKey {
    Int(i64),
    Bool(bool),
    Str(Box<str>), // Actual string content, not pointer address
}

/// Borrowed map key: what a lookup is performed with. Variant order defines
/// the ordering between key types (a map only ever holds one type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum KeyRef<'a> {
    Int(i64),
    Bool(bool),
    Str(&'a str),
}

/// Anything that can be viewed as a [`KeyRef`]. `BTreeMap` lookups take a
/// `&dyn AsKeyRef`, which both `MapKey` and `KeyRef` coerce to, so a string
/// key can be looked up from a borrowed `&str` without building a `MapKey`.
pub(crate) trait AsKeyRef {
    fn as_key_ref(&self) -> KeyRef<'_>;
}

impl AsKeyRef for MapKey {
    fn as_key_ref(&self) -> KeyRef<'_> {
        match self {
            MapKey::Int(v) => KeyRef::Int(*v),
            MapKey::Bool(b) => KeyRef::Bool(*b),
            MapKey::Str(s) => KeyRef::Str(s),
        }
    }
}

impl AsKeyRef for KeyRef<'_> {
    fn as_key_ref(&self) -> KeyRef<'_> {
        *self
    }
}

impl<'a> Borrow<dyn AsKeyRef + 'a> for MapKey {
    fn borrow(&self) -> &(dyn AsKeyRef + 'a) {
        self
    }
}

impl PartialEq for dyn AsKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.as_key_ref() == other.as_key_ref()
    }
}

impl Eq for dyn AsKeyRef + '_ {}

impl PartialOrd for dyn AsKeyRef + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for dyn AsKeyRef + '_ {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_key_ref().cmp(&other.as_key_ref())
    }
}

impl PartialEq for MapKey {
    fn eq(&self, other: &Self) -> bool {
        self.as_key_ref() == other.as_key_ref()
    }
}

impl Eq for MapKey {}

impl PartialOrd for MapKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MapKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_key_ref().cmp(&other.as_key_ref())
    }
}

impl From<KeyRef<'_>> for MapKey {
    fn from(key: KeyRef<'_>) -> Self {
        match key {
            KeyRef::Int(v) => MapKey::Int(v),
            KeyRef::Bool(b) => MapKey::Bool(b),
            KeyRef::Str(s) => MapKey::Str(s.into()),
        }
    }
}

/// Renders a key the way Lift displays it: ints and booleans bare, strings
/// in single quotes.
impl fmt::Display for KeyRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyRef::Int(v) => write!(f, "{v}"),
            KeyRef::Bool(b) => write!(f, "{b}"),
            KeyRef::Str(s) => write!(f, "'{s}'"),
        }
    }
}

impl fmt::Display for MapKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_key_ref().fmt(f)
    }
}

impl MapKey {
    /// Convert MapKey back to i64 for FFI (used when iterating keys). A
    /// string key becomes a new refcounted string owned by the caller.
    pub(crate) fn to_i64(&self) -> i64 {
        match self {
            MapKey::Int(v) => *v,
            MapKey::Bool(b) => i64::from(*b),
            MapKey::Str(s) => alloc_rc_string(s) as i64,
        }
    }
}

/// View an FFI key value as a borrowed key according to the map's key type.
///
/// # Safety
/// For `TYPE_STR`, `val` must be a live Lift string that outlives the result.
unsafe fn key_ref<'a>(val: i64, key_type: i8) -> KeyRef<'a> {
    match key_type {
        TYPE_INT => KeyRef::Int(val),
        TYPE_BOOL => KeyRef::Bool(val != 0),
        // SAFETY: live Lift string (contract).
        TYPE_STR => KeyRef::Str(unsafe { str_view(val as *const c_char) }),
        _ => runtime_error("internal error: unsupported map key type"),
    }
}

/// Runtime representation of a map.
#[repr(C)]
pub struct LiftMap {
    pub refcount: i64,
    pub entries: BTreeMap<MapKey, i64>,
    pub key_type: i8,   // Type tag for keys (TYPE_INT, TYPE_STR, etc.)
    pub value_type: i8, // Type tag for values
}

/// Borrow a map; null is an internal error.
///
/// # Safety
/// `map` must be null or a live map that outlives the returned reference.
unsafe fn map_ref<'a>(map: *const LiftMap) -> &'a LiftMap {
    if map.is_null() {
        runtime_error("internal error: null map");
    }
    // SAFETY: non-null live map (contract).
    unsafe { &*map }
}

/// Create an empty map. `capacity` is accepted for symmetry with lists but a
/// `BTreeMap` does not preallocate.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_map_new(capacity: i64, key_type: i8, value_type: i8) -> *mut LiftMap {
    let _ = capacity;
    Box::into_raw(Box::new(LiftMap {
        refcount: 1,
        entries: BTreeMap::new(),
        key_type,
        value_type,
    }))
}

/// # Safety
/// `map` is live. The result owns a retained reference to each shared value.
unsafe fn copy_map(map: *const LiftMap) -> *mut LiftMap {
    let m = unsafe { map_ref(map) };
    for &v in m.entries.values() {
        unsafe {
            retain_heap_value(v, m.value_type);
        }
    }
    Box::into_raw(Box::new(LiftMap {
        refcount: 1,
        entries: m.entries.clone(),
        key_type: m.key_type,
        value_type: m.value_type,
    }))
}
/// # Safety
/// The map, key and value are live and borrowed for this call.
pub unsafe extern "C" fn lift_map_with(map: *const LiftMap, key: i64, value: i64) -> *mut LiftMap {
    let copy = unsafe { copy_map(map) };
    unsafe {
        retain_heap_value(value, (*copy).value_type);
        lift_map_set(copy, key, value);
    }
    copy
}
/// # Safety
/// The map and key are live and borrowed for this call.
pub unsafe extern "C" fn lift_map_without(map: *const LiftMap, key: i64) -> *mut LiftMap {
    let copy = unsafe { copy_map(map) };
    unsafe {
        let k = key_ref(key, (*copy).key_type);
        if let Some(v) = (*copy).entries.remove(&k as &dyn AsKeyRef) {
            release_heap_value(v, (*copy).value_type);
        }
    }
    copy
}

/// Insert or overwrite `key -> value`. Overwriting releases the old value if
/// it is heap-typed. The key is only copied when it is new.
///
/// # Safety
/// `map` must be a live map; `key` a value of its key type; a heap `value` a
/// live value whose reference the map takes over.
#[no_mangle]
pub unsafe extern "C" fn lift_map_set(map: *mut LiftMap, key: i64, value: i64) {
    if map.is_null() {
        runtime_error("internal error: null map");
    }
    // SAFETY: non-null live map and key (contract).
    let (map_ref, key) = unsafe { (&mut *map, key_ref(key, (*map).key_type)) };
    match map_ref.entries.get_mut(&key as &dyn AsKeyRef) {
        Some(slot) => {
            let old = std::mem::replace(slot, value);
            if is_heap_type_tag(map_ref.value_type) {
                // SAFETY: the old value was a live value owned by the map.
                unsafe { release_heap_value(old, map_ref.value_type) };
            }
        }
        None => {
            map_ref.entries.insert(MapKey::from(key), value);
        }
    }
}

/// The value for `key`, retained so the caller owns a reference. A missing
/// key is a runtime error.
///
/// # Safety
/// `map` must be a live map and `key` a value of its key type.
#[no_mangle]
pub unsafe extern "C" fn lift_map_get(map: *const LiftMap, key: i64) -> i64 {
    // SAFETY: live map and key (contract).
    let (map_ref, key) = unsafe { (map_ref(map), key_ref(key, (*map).key_type)) };
    let val = match map_ref.entries.get(&key as &dyn AsKeyRef) {
        Some(&val) => val,
        None => runtime_error(&format!("Key {key} not found in map")),
    };
    if is_heap_type_tag(map_ref.value_type) {
        // SAFETY: live value (contract).
        unsafe { retain_heap_value(val, map_ref.value_type) };
    }
    val
}

/// Number of entries.
///
/// # Safety
/// `map` must be a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_map_len(map: *const LiftMap) -> i64 {
    // SAFETY: live map (contract).
    unsafe { map_ref(map) }.entries.len() as i64
}

/// Alias of [`lift_map_release`].
///
/// # Safety
/// As for `lift_map_release`.
#[no_mangle]
pub unsafe extern "C" fn lift_map_free(map: *mut LiftMap) {
    // SAFETY: forwarded contract.
    unsafe { lift_map_release(map) }
}

/// Increment the refcount (no-op for null).
///
/// # Safety
/// `map` must be null or a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_map_retain(map: *mut LiftMap) {
    if map.is_null() {
        return;
    }
    // SAFETY: non-null live map (contract).
    unsafe { (*map).refcount += 1 };
}

/// Decrement the refcount, releasing the values and freeing the map when it
/// reaches zero (no-op for null). A count already at zero or below is an
/// internal error.
///
/// # Safety
/// `map` must be null or a live map; after the final release it must not be
/// used again.
#[no_mangle]
pub unsafe extern "C" fn lift_map_release(map: *mut LiftMap) {
    if map.is_null() {
        return;
    }
    // SAFETY: non-null live map (contract).
    unsafe {
        match (*map).refcount {
            1 => {
                let owned = Box::from_raw(map);
                // MapKey::Str stores Rust strings, dropped with the BTreeMap.
                if is_heap_type_tag(owned.value_type) {
                    for &val in owned.entries.values() {
                        release_heap_value(val, owned.value_type);
                    }
                }
            }
            n if n > 1 => (*map).refcount = n - 1,
            _ => runtime_error(REFCOUNT_UNDERFLOW),
        }
    }
}

// ----- Map methods -----------------------------------------------------------

/// The keys in key order as a new list (string keys are fresh strings).
///
/// # Safety
/// `map` must be a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_map_keys(map: *const LiftMap) -> *mut LiftList {
    // SAFETY: live map (contract).
    let map_ref = unsafe { map_ref(map) };
    let keys: Vec<i64> = map_ref.entries.keys().map(MapKey::to_i64).collect();
    new_list(keys, map_ref.key_type)
}

/// The values in key order as a new list (heap values retained).
///
/// # Safety
/// `map` must be a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_map_values(map: *const LiftMap) -> *mut LiftList {
    // SAFETY: live map (contract).
    let map_ref = unsafe { map_ref(map) };
    let values: Vec<i64> = map_ref.entries.values().copied().collect();
    if is_heap_type_tag(map_ref.value_type) {
        for &val in &values {
            // SAFETY: live value (contract).
            unsafe { retain_heap_value(val, map_ref.value_type) };
        }
    }
    new_list(values, map_ref.value_type)
}

/// Whether `key` is present.
///
/// # Safety
/// `map` must be a live map and `key` a value of its key type.
#[no_mangle]
pub unsafe extern "C" fn lift_map_contains_key(map: *const LiftMap, key: i64) -> i8 {
    // SAFETY: live map and key (contract).
    let (map_ref, key) = unsafe { (map_ref(map), key_ref(key, (*map).key_type)) };
    i8::from(map_ref.entries.contains_key(&key as &dyn AsKeyRef))
}

/// Whether the map has no entries.
///
/// # Safety
/// `map` must be a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_map_is_empty(map: *const LiftMap) -> i8 {
    // SAFETY: live map (contract).
    i8::from(unsafe { map_ref(map) }.entries.is_empty())
}

/// Structural equality: same key and value types, same entries, with values
/// compared by [`values_equal`]. Two nulls are equal.
///
/// # Safety
/// Each argument must be null or a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_map_eq(a: *const LiftMap, b: *const LiftMap) -> i8 {
    if a.is_null() || b.is_null() {
        return i8::from(a.is_null() && b.is_null());
    }
    // SAFETY: non-null live maps (contract).
    let (m1, m2) = unsafe { (&*a, &*b) };
    let equal = m1.key_type == m2.key_type
        && m1.value_type == m2.value_type
        && m1.entries.len() == m2.entries.len()
        && m1
            .entries
            .iter()
            .zip(&m2.entries)
            .all(|((k1, &v1), (k2, &v2))| {
                // SAFETY: live values of the shared value type (contract).
                k1 == k2 && unsafe { values_equal(v1, m1.value_type, v2, m2.value_type) }
            });
    i8::from(equal)
}
