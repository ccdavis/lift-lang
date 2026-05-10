// Output formatting — `lift_output_*` functions invoked by JIT-compiled code,
// plus the recursive format_*_inline helpers used to render nested
// collections without trailing whitespace.

use std::os::raw::c_char;

use super::lists::LiftList;
use super::maps::{LiftMap, MapKey};
use super::structs::LiftStruct;
use super::{TYPE_BOOL, TYPE_FLT, TYPE_INT, TYPE_LIST, TYPE_MAP, TYPE_STR, TYPE_STRUCT};

#[no_mangle]
pub unsafe extern "C" fn lift_output_int(value: i64) {
    print!("{} ", value);
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_float(value: f64) {
    print!("{} ", value);
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_bool(value: i8) {
    print!("{} ", if value != 0 { "true" } else { "false" });
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_str(ptr: *const c_char) {
    if ptr.is_null() {
        return;
    }
    let c_str = std::ffi::CStr::from_ptr(ptr);
    if let Ok(s) = c_str.to_str() {
        // Lift strings include quotes - output them as-is to match interpreter
        print!("{} ", s);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_newline() {
    println!();
}

/// Format a list inline (without trailing space) for nested collections.
unsafe fn format_list_inline(ptr: *const LiftList) {
    if ptr.is_null() {
        print!("[]");
        return;
    }
    let list = &*ptr;
    print!("[");
    for (i, &val) in list.elements.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        format_value_inline(val, list.elem_type);
    }
    print!("]");
}

/// Format a map inline (without trailing space) for nested collections.
unsafe fn format_map_inline(ptr: *const LiftMap) {
    if ptr.is_null() {
        print!("{{}}");
        return;
    }
    let map = &*ptr;
    print!("{{");
    let mut keys: Vec<_> = map.entries.keys().collect();
    keys.sort();

    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        let val = map.entries[key];

        // Format key
        match key {
            MapKey::Int(v) => print!("{}", v),
            MapKey::Bool(b) => print!("{}", if *b { "true" } else { "false" }),
            MapKey::Str(s) => print!("{}", s),
        };
        print!(":");

        // Format value
        format_value_inline(val, map.value_type);
    }
    print!("}}");
}

/// Format a struct inline (without trailing space). Public to the crate so
/// `lift_output_struct` (also here) can call it; format_value_inline reaches
/// it directly within this module.
unsafe fn format_struct_inline(ptr: *const LiftStruct) {
    if ptr.is_null() {
        print!("{{}}");
        return;
    }
    let s = &*ptr;
    print!("{} {{ ", s.type_name);

    // Sort fields by name for consistent output
    let mut field_names: Vec<&String> = s.fields.keys().collect();
    field_names.sort();

    for (i, field_name) in field_names.iter().enumerate() {
        if i > 0 {
            print!(", ");
        }
        let field_value = &s.fields[*field_name];
        print!("{}: ", field_name);
        format_value_inline(field_value.value, field_value.type_tag);
    }
    print!(" }}");
}

/// Format a value inline (without trailing space) based on its type tag.
unsafe fn format_value_inline(val: i64, type_tag: i8) {
    match type_tag {
        TYPE_INT => print!("{}", val),
        TYPE_FLT => {
            let f = f64::from_bits(val as u64);
            print!("{}", f);
        }
        TYPE_BOOL => print!("{}", if val != 0 { "true" } else { "false" }),
        TYPE_STR => {
            let str_ptr = val as *const c_char;
            if !str_ptr.is_null() {
                if let Ok(s) = std::ffi::CStr::from_ptr(str_ptr).to_str() {
                    print!("{}", s);
                }
            }
        }
        TYPE_LIST => {
            let nested_ptr = val as *const LiftList;
            if !nested_ptr.is_null() {
                format_list_inline(nested_ptr);
            }
        }
        TYPE_MAP => {
            let map_ptr = val as *const LiftMap;
            if !map_ptr.is_null() {
                format_map_inline(map_ptr);
            }
        }
        TYPE_STRUCT => {
            let struct_ptr = val as *const LiftStruct;
            if !struct_ptr.is_null() {
                format_struct_inline(struct_ptr);
            }
        }
        _ => print!("{}", val),
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_list(ptr: *const LiftList) {
    if ptr.is_null() {
        print!("[] ");
        return;
    }
    let list = &*ptr;
    print!("[");
    for (i, &val) in list.elements.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        // Format element based on its type
        match list.elem_type {
            TYPE_INT => print!("{}", val),
            TYPE_FLT => {
                let f = f64::from_bits(val as u64);
                print!("{}", f);
            }
            TYPE_BOOL => print!("{}", if val != 0 { "true" } else { "false" }),
            TYPE_STR => {
                // val is a pointer to a C string
                let str_ptr = val as *const c_char;
                if !str_ptr.is_null() {
                    let c_str = std::ffi::CStr::from_ptr(str_ptr);
                    if let Ok(s) = c_str.to_str() {
                        print!("{}", s); // Strings already have quotes
                    }
                }
            }
            TYPE_LIST => {
                // val is a pointer to a nested LiftList - recursively format
                let nested_ptr = val as *const LiftList;
                if !nested_ptr.is_null() {
                    format_list_inline(nested_ptr);
                }
            }
            TYPE_MAP => {
                // val is a pointer to a LiftMap - recursively format
                let map_ptr = val as *const LiftMap;
                if !map_ptr.is_null() {
                    format_map_inline(map_ptr);
                }
            }
            _ => print!("{}", val), // Fallback for other types
        }
    }
    print!("] ");
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_map(ptr: *const LiftMap) {
    if ptr.is_null() {
        print!("{{}} ");
        return;
    }
    let map = &*ptr;
    print!("{{");
    let mut keys: Vec<_> = map.entries.keys().collect();

    // Sort keys (MapKey implements Ord via derived traits)
    keys.sort();

    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        let val = map.entries[key];

        // Format key based on its type
        match key {
            MapKey::Int(v) => print!("{}", v),
            MapKey::Bool(b) => print!("{}", if *b { "true" } else { "false" }),
            MapKey::Str(s) => print!("{}", s),
        };
        print!(":");

        // Format value (handles nested collections)
        format_value_inline(val, map.value_type);
    }
    print!("}} ");
}

/// Output a struct (pretty-print with trailing space).
#[no_mangle]
pub unsafe extern "C" fn lift_output_struct(s: *const LiftStruct) {
    if s.is_null() {
        print!("{{}} ");
        return;
    }
    format_struct_inline(s);
    print!(" ");
}
