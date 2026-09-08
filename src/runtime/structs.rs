//! LiftStruct — runtime representation of user-defined struct values.
//!
//! A struct value holds its field values in declaration order. The type
//! name, the field names and the field type tags live in a [`LiftStructType`]
//! descriptor that every value of the type shares: codegen interns one
//! descriptor per struct type with [`intern_struct_type`] while it compiles,
//! embeds its address in the code, and addresses fields by declaration
//! index, so no field name is hashed or copied at run time. Descriptors live
//! in a thread-local registry until [`lift_struct_types_cleanup`], which the
//! compiler calls after the program has run (like the string literal pool).
//!
//! The shared output formatter (`runtime/output.rs`) renders a struct through
//! `s.type_name` and `s.fields[&name]` in name order; [`StructTypeName`] and
//! [`StructFields`] give it that view over the index-based storage.
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`: every `LiftStruct`
//! pointer must be null or live, every `LiftStructType` pointer must come
//! from [`intern_struct_type`] and be used only before the cleanup, and
//! heap-typed field values must be live values of the field's tagged type.
#![warn(unsafe_op_in_unsafe_fn)]

use std::cell::RefCell;
use std::fmt;
use std::ops::Index;

use super::{
    is_heap_type_tag, release_heap_value, retain_heap_value, runtime_error, values_equal,
    REFCOUNT_UNDERFLOW,
};

/// One field of a struct type: its name and the type tag of its values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructFieldDef {
    pub name: String,
    pub type_tag: i8,
}

/// The descriptor shared by every value of one struct type.
#[derive(Debug, PartialEq, Eq)]
pub struct LiftStructType {
    pub name: String,
    pub fields: Vec<StructFieldDef>,
}

thread_local! {
    // Boxed so that a descriptor's address stays stable when the registry
    // grows: compiled code holds these addresses.
    #[allow(clippy::vec_box)]
    static STRUCT_TYPES: RefCell<Vec<Box<LiftStructType>>> = const { RefCell::new(Vec::new()) };
}

/// Return the descriptor for the struct type `name` with the given fields
/// (name and type tag, in declaration order), creating it on first use. The
/// address is stable until [`lift_struct_types_cleanup`].
pub fn intern_struct_type(name: &str, fields: &[(&str, i8)]) -> *const LiftStructType {
    STRUCT_TYPES.with(|types| {
        let mut types = types.borrow_mut();
        let same = |t: &LiftStructType| {
            t.name == name
                && t.fields.len() == fields.len()
                && t.fields
                    .iter()
                    .zip(fields)
                    .all(|(f, (n, tag))| f.name == *n && f.type_tag == *tag)
        };
        if let Some(existing) = types.iter().find(|t| same(t)) {
            return &**existing as *const LiftStructType;
        }
        types.push(Box::new(LiftStructType {
            name: name.to_string(),
            fields: fields
                .iter()
                .map(|(n, tag)| StructFieldDef {
                    name: n.to_string(),
                    type_tag: *tag,
                })
                .collect(),
        }));
        &**types.last().expect("just pushed") as *const LiftStructType
    })
}

/// Free every interned struct type descriptor.
///
/// # Safety
/// No struct value may be alive, and no descriptor pointer may be used,
/// after this call.
pub unsafe fn lift_struct_types_cleanup() {
    STRUCT_TYPES.with(|types| types.borrow_mut().clear());
}

/// Borrow a descriptor; null is an internal error.
///
/// # Safety
/// `ty` must be null or a live descriptor that outlives the reference.
unsafe fn type_ref<'a>(ty: *const LiftStructType) -> &'a LiftStructType {
    if ty.is_null() {
        runtime_error("internal error: null struct type");
    }
    // SAFETY: non-null live descriptor (contract).
    unsafe { &*ty }
}

/// A struct's type, as seen from a value; displays as the type's name.
pub struct StructTypeName(*const LiftStructType);

impl fmt::Display for StructTypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // SAFETY: a value's descriptor outlives the value (module contract).
        f.write_str(&unsafe { type_ref(self.0) }.name)
    }
}

/// Field value with type information.
#[derive(Debug, Clone, Copy)]
pub struct StructFieldValue {
    pub type_tag: i8,
    pub value: i64,
}

/// The field values of a struct, in declaration order. Indexable by field
/// name as well (`fields[&name]`), which is how the output formatter reads
/// them; that lookup scans the descriptor's names and is not used by
/// compiled code.
pub struct StructFields {
    ty: *const LiftStructType,
    values: Vec<StructFieldValue>,
}

impl StructFields {
    fn descriptor(&self) -> &LiftStructType {
        // SAFETY: a value's descriptor outlives the value (module contract).
        unsafe { type_ref(self.ty) }
    }

    /// The field names, in declaration order.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.descriptor().fields.iter().map(|f| &f.name)
    }

    /// The field values, in declaration order.
    pub fn values(&self) -> impl Iterator<Item = &StructFieldValue> {
        self.values.iter()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

impl Index<&String> for StructFields {
    type Output = StructFieldValue;

    fn index(&self, name: &String) -> &StructFieldValue {
        match self
            .descriptor()
            .fields
            .iter()
            .position(|f| &f.name == name)
        {
            Some(i) => &self.values[i],
            None => runtime_error(&format!(
                "internal error: struct {} has no field '{name}'",
                self.descriptor().name
            )),
        }
    }
}

/// Runtime representation of a struct value.
#[repr(C)]
pub struct LiftStruct {
    pub refcount: i64,
    pub type_name: StructTypeName,
    pub fields: StructFields,
}

/// Borrow a struct; null is an internal error.
///
/// # Safety
/// `s` must be null or a live struct that outlives the returned reference.
unsafe fn struct_ref<'a>(s: *const LiftStruct) -> &'a LiftStruct {
    if s.is_null() {
        runtime_error("internal error: null struct");
    }
    // SAFETY: non-null live struct (contract).
    unsafe { &*s }
}

/// The value slot for field `index` of `s`, or an internal error when the
/// index is outside the type's fields.
///
/// # Safety
/// `s` must be a live struct.
unsafe fn field_slot<'a>(s: *mut LiftStruct, index: i64) -> &'a mut StructFieldValue {
    if s.is_null() {
        runtime_error("internal error: null struct");
    }
    // SAFETY: non-null live struct (contract).
    let fields = unsafe { &mut (*s).fields };
    match usize::try_from(index)
        .ok()
        .and_then(|i| fields.values.get_mut(i))
    {
        Some(slot) => slot,
        None => runtime_error(&format!(
            "internal error: struct field index {index} out of range"
        )),
    }
}

/// Create a value of type `ty` with refcount 1. Every field starts as zero
/// (a null pointer for heap-typed fields), tagged with its declared type.
///
/// # Safety
/// `ty` must be a live descriptor from [`intern_struct_type`].
#[no_mangle]
pub unsafe extern "C" fn lift_struct_new(ty: *const LiftStructType) -> *mut LiftStruct {
    // SAFETY: live descriptor (contract).
    let descriptor = unsafe { type_ref(ty) };
    let values = descriptor
        .fields
        .iter()
        .map(|f| StructFieldValue {
            type_tag: f.type_tag,
            value: 0,
        })
        .collect();
    Box::into_raw(Box::new(LiftStruct {
        refcount: 1,
        type_name: StructTypeName(ty),
        fields: StructFields { ty, values },
    }))
}

/// Store `value` in field `index`, releasing the heap value that was there.
/// The struct takes over the caller's reference to a heap `value`.
///
/// # Safety
/// `s` must be a live struct; a heap `value` must be a live value of the
/// field's tagged type.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_set_field(s: *mut LiftStruct, index: i64, value: i64) {
    // SAFETY: live struct (contract).
    let slot = unsafe { field_slot(s, index) };
    let old = std::mem::replace(&mut slot.value, value);
    if is_heap_type_tag(slot.type_tag) {
        // SAFETY: the old value was a live value owned by the struct (or null).
        unsafe { release_heap_value(old, slot.type_tag) };
    }
}

/// The value of field `index`, retained so the caller owns a reference.
///
/// # Safety
/// `s` must be a live struct.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_get_field(s: *const LiftStruct, index: i64) -> i64 {
    // SAFETY: live struct (contract); the slot is only read.
    let slot = unsafe { field_slot(s as *mut LiftStruct, index) };
    if is_heap_type_tag(slot.type_tag) {
        // SAFETY: live field value (contract).
        unsafe { retain_heap_value(slot.value, slot.type_tag) };
    }
    slot.value
}

/// Whether `s` has descriptor `ty`. Interning makes pointer comparison
/// sufficient and keeps enum match dispatch constant-time.
///
/// # Safety
/// `s` must be a live struct and `ty` a live interned descriptor.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_is_type(
    s: *const LiftStruct,
    ty: *const LiftStructType,
) -> i8 {
    if s.is_null() || ty.is_null() {
        return 0;
    }
    // SAFETY: both pointers are live by contract.
    i8::from(unsafe { std::ptr::eq((*s).fields.ty, ty) })
}

/// Increment the refcount (no-op for null).
///
/// # Safety
/// `s` must be null or a live struct.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_retain(s: *mut LiftStruct) {
    if s.is_null() {
        return;
    }
    // SAFETY: non-null live struct (contract).
    unsafe { (*s).refcount += 1 };
}

/// Decrement the refcount, releasing heap-typed fields and freeing the struct
/// when it reaches zero (no-op for null). A count already at zero or below is
/// an internal error.
///
/// # Safety
/// `s` must be null or a live struct; after the final release it must not be
/// used again.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_release(s: *mut LiftStruct) {
    if s.is_null() {
        return;
    }
    // SAFETY: non-null live struct (contract).
    unsafe {
        match (*s).refcount {
            1 => {
                let owned = Box::from_raw(s);
                for field in owned.fields.values() {
                    if is_heap_type_tag(field.type_tag) {
                        release_heap_value(field.value, field.type_tag);
                    }
                }
            }
            n if n > 1 => (*s).refcount = n - 1,
            _ => runtime_error(REFCOUNT_UNDERFLOW),
        }
    }
}

/// Structural equality: the same struct type (by descriptor, or by type name
/// and field names when the descriptors differ) and every field equal under
/// [`values_equal`]. Two nulls are equal.
///
/// # Safety
/// Each argument must be null or a live struct.
#[no_mangle]
pub unsafe extern "C" fn lift_struct_eq(a: *const LiftStruct, b: *const LiftStruct) -> i8 {
    if a.is_null() || b.is_null() {
        return i8::from(a.is_null() && b.is_null());
    }
    // SAFETY: non-null live structs (contract).
    let (s1, s2) = unsafe { (struct_ref(a), struct_ref(b)) };
    let (t1, t2) = (s1.fields.descriptor(), s2.fields.descriptor());
    let same_type = std::ptr::eq(t1, t2)
        || (t1.name == t2.name
            && t1.fields.len() == t2.fields.len()
            && t1
                .fields
                .iter()
                .zip(&t2.fields)
                .all(|(f1, f2)| f1.name == f2.name));
    if !same_type {
        return 0;
    }
    let equal = s1
        .fields
        .values()
        .zip(s2.fields.values())
        // SAFETY: live field values of their tagged types (contract).
        .all(|(v1, v2)| unsafe { values_equal(v1.value, v1.type_tag, v2.value, v2.type_tag) });
    i8::from(equal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{
        free_lift_string, lift_str_eq, make_lift_string, TYPE_FLT, TYPE_INT, TYPE_STR,
    };

    #[test]
    fn fields_are_indexed_in_declaration_order_and_named_for_output() {
        unsafe {
            let ty = intern_struct_type("Person", &[("name", TYPE_STR), ("age", TYPE_INT)]);
            assert_eq!(
                ty,
                intern_struct_type("Person", &[("name", TYPE_STR), ("age", TYPE_INT)]),
                "descriptors are interned"
            );
            let s = lift_struct_new(ty);
            let name = make_lift_string("Ada");
            lift_struct_set_field(s, 0, name as i64);
            lift_struct_set_field(s, 1, 36);
            assert_eq!(lift_struct_get_field(s, 1), 36);
            let got = lift_struct_get_field(s, 0) as *mut std::os::raw::c_char;
            assert_eq!(lift_str_eq(got, name), 1);
            // get_field retained the string for us.
            assert_eq!(*((name as *const u8).sub(16) as *const i64), 2);
            free_lift_string(got);

            let value = &*s;
            let names: Vec<&String> = value.fields.keys().collect();
            assert_eq!(names, [&"name".to_string(), &"age".to_string()]);
            assert_eq!(value.fields[&"age".to_string()].value, 36);
            assert_eq!(value.type_name.to_string(), "Person");

            // Overwriting a heap field releases the old value.
            let other = make_lift_string("Grace");
            lift_struct_set_field(s, 0, other as i64);
            lift_struct_release(s);
            lift_struct_types_cleanup();
        }
    }

    #[test]
    fn equality_is_structural_and_nominal() {
        unsafe {
            let point = intern_struct_type("Point", &[("x", TYPE_FLT), ("y", TYPE_FLT)]);
            let a = lift_struct_new(point);
            lift_struct_set_field(a, 0, 1.5f64.to_bits() as i64);
            lift_struct_set_field(a, 1, 0.0f64.to_bits() as i64);
            let b = lift_struct_new(point);
            lift_struct_set_field(b, 0, 1.5f64.to_bits() as i64);
            lift_struct_set_field(b, 1, (-0.0f64).to_bits() as i64);
            assert_eq!(lift_struct_eq(a, b), 1, "-0.0 = 0.0 field by field");
            lift_struct_set_field(b, 1, 2.0f64.to_bits() as i64);
            assert_eq!(lift_struct_eq(a, b), 0);

            let other = intern_struct_type("Vec2", &[("x", TYPE_FLT), ("y", TYPE_FLT)]);
            let c = lift_struct_new(other);
            lift_struct_set_field(c, 0, 1.5f64.to_bits() as i64);
            lift_struct_set_field(c, 1, 0.0f64.to_bits() as i64);
            assert_eq!(lift_struct_eq(a, c), 0, "same fields, different type name");

            lift_struct_release(a);
            lift_struct_release(b);
            lift_struct_release(c);
            lift_struct_types_cleanup();
        }
    }
}
