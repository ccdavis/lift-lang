//! Output formatting — `lift_output_*` functions invoked by JIT-compiled code,
//! plus the recursive `format_*_inline` helpers used to render nested
//! collections without trailing whitespace.
//!
//! Every `lift_output_*` call takes the stdout lock once and writes through
//! it with `write!`, so a failed write is reported instead of panicking: a
//! broken pipe (the reader went away) ends the program quietly with status 0,
//! any other error is a runtime error.
//!
//! # Safety
//! See the module-level contract in `runtime/mod.rs`. Strings print in single
//! quotes; every nested heap value must be live for its type tag.
#![warn(unsafe_op_in_unsafe_fn)]

use std::io::{self, StdoutLock, Write};
use std::os::raw::c_char;

use super::lists::LiftList;
use super::maps::LiftMap;
use super::range::LiftRange;
use super::strings::str_view;
use super::structs::LiftStruct;
use super::{
    runtime_error, TYPE_BOOL, TYPE_FLT, TYPE_INT, TYPE_LIST, TYPE_MAP, TYPE_RANGE, TYPE_STR,
    TYPE_STRUCT,
};

/// Run `f` with the locked stdout handle, handling a failed write.
pub(crate) fn with_stdout(f: impl FnOnce(&mut StdoutLock<'static>) -> io::Result<()>) {
    let mut out = io::stdout().lock();
    if let Err(e) = f(&mut out) {
        output_failed(e);
    }
}

thread_local! {
    /// Whether the next value starts a line. `output(a, b)` compiles to one
    /// `lift_output_*` call per value and a newline; values are separated by
    /// single spaces with nothing trailing (docs/SEMANTICS.md), so a value
    /// writes its separator first unless it begins the line.
    static AT_LINE_START: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Write one output value, preceded by a space unless it starts the line.
pub(crate) fn output_value(f: impl FnOnce(&mut StdoutLock<'static>) -> io::Result<()>) {
    let first = AT_LINE_START.with(|c| c.replace(false));
    with_stdout(|out| {
        if !first {
            write!(out, " ")?;
        }
        f(out)
    });
}

fn output_failed(e: io::Error) -> ! {
    if e.kind() == io::ErrorKind::BrokenPipe {
        // The reader closed the pipe (`lift prog.lt | head`): not an error.
        std::process::exit(0);
    }
    runtime_error(&format!("could not write to stdout: {e}"))
}

/// Print an integer as one output value.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_output_int(value: i64) {
    output_value(|out| write!(out, "{}", value));
}

/// Print a float as one output value.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_output_float(value: f64) {
    output_value(|out| write!(out, "{}", value));
}

/// Print `true`/`false` as one output value.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_output_bool(value: i8) {
    output_value(|out| write!(out, "{}", if value != 0 { "true" } else { "false" }));
}

/// Print a string in single quotes as one output value.
///
/// # Safety
/// `ptr` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_output_str(ptr: *const c_char) {
    // SAFETY: live Lift string (contract).
    let s = unsafe { str_view(ptr) };
    output_value(|out| write!(out, "'{}'", s));
}

/// Print a string's content, without quotes, as one output value. Used for
/// values that have no runtime formatter and whose text is fixed at compile
/// time, such as functions (`<fn(Int): Int>`).
///
/// # Safety
/// `ptr` must be a live Lift string.
#[no_mangle]
pub unsafe extern "C" fn lift_output_text(ptr: *const c_char) {
    // SAFETY: live Lift string (contract).
    let s = unsafe { str_view(ptr) };
    output_value(|out| write!(out, "{}", s));
}

/// End the current output line.
///
/// # Safety
/// Always safe to call.
#[no_mangle]
pub unsafe extern "C" fn lift_output_newline() {
    with_stdout(|out| writeln!(out));
    AT_LINE_START.with(|c| c.set(true));
}

/// Format a list inline (without trailing space) for nested collections.
///
/// # Safety
/// `ptr` must be a live list.
unsafe fn format_list_inline(out: &mut StdoutLock<'_>, ptr: *const LiftList) -> io::Result<()> {
    if ptr.is_null() {
        runtime_error("internal error: null list");
    }
    // SAFETY: non-null live list (contract).
    let list = unsafe { &*ptr };
    write!(out, "[")?;
    for (i, &val) in list.elements.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        // SAFETY: live element (contract).
        unsafe { format_value_inline(out, val, list.elem_type)? };
    }
    write!(out, "]")
}

/// Format a map inline (without trailing space) in key order.
///
/// # Safety
/// `ptr` must be a live map.
unsafe fn format_map_inline(out: &mut StdoutLock<'_>, ptr: *const LiftMap) -> io::Result<()> {
    if ptr.is_null() {
        runtime_error("internal error: null map");
    }
    // SAFETY: non-null live map (contract).
    let map = unsafe { &*ptr };
    write!(out, "{{")?;
    for (i, (key, &val)) in map.entries.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(out, "{}:", key)?;
        // SAFETY: live value (contract).
        unsafe { format_value_inline(out, val, map.value_type)? };
    }
    write!(out, "}}")
}

/// Format a struct inline (without trailing space), fields in name order.
///
/// # Safety
/// `ptr` must be a live struct.
unsafe fn format_struct_inline(out: &mut StdoutLock<'_>, ptr: *const LiftStruct) -> io::Result<()> {
    if ptr.is_null() {
        runtime_error("internal error: null struct");
    }
    // SAFETY: non-null live struct (contract).
    let s = unsafe { &*ptr };
    write!(out, "{} {{ ", s.type_name)?;

    // Sort fields by name for consistent output
    let mut field_names: Vec<&String> = s.fields.keys().collect();
    field_names.sort();

    for (i, field_name) in field_names.iter().enumerate() {
        if i > 0 {
            write!(out, ", ")?;
        }
        let field_value = &s.fields[*field_name];
        write!(out, "{}: ", field_name)?;
        // SAFETY: live field value (contract).
        unsafe { format_value_inline(out, field_value.value, field_value.type_tag)? };
    }
    write!(out, " }}")
}

/// Format a range inline (without trailing space).
///
/// # Safety
/// `ptr` must be a live range.
unsafe fn format_range_inline(out: &mut StdoutLock<'_>, ptr: *const LiftRange) -> io::Result<()> {
    // SAFETY: live range (contract).
    let r = unsafe { super::range::range_ref(ptr) };
    write!(out, "{}..{}", r.start, r.end)
}

/// Format a value inline (without trailing space) based on its type tag.
///
/// # Safety
/// `val` must be a live value of the type named by `type_tag`.
unsafe fn format_value_inline(out: &mut StdoutLock<'_>, val: i64, type_tag: i8) -> io::Result<()> {
    // SAFETY: live value of the tagged type (contract).
    unsafe {
        match type_tag {
            TYPE_INT => write!(out, "{}", val),
            TYPE_FLT => write!(out, "{}", f64::from_bits(val as u64)),
            TYPE_BOOL => write!(out, "{}", if val != 0 { "true" } else { "false" }),
            TYPE_STR => write!(out, "'{}'", str_view(val as *const c_char)),
            TYPE_LIST => format_list_inline(out, val as *const LiftList),
            TYPE_MAP => format_map_inline(out, val as *const LiftMap),
            TYPE_RANGE => format_range_inline(out, val as *const LiftRange),
            super::TYPE_SET => write!(out, "{}", (*(val as *const super::LiftSet)).value),
            TYPE_STRUCT => format_struct_inline(out, val as *const LiftStruct),
            _ => write!(out, "{}", val),
        }
    }
}

/// Print a list as one output value.
///
/// # Safety
/// `ptr` must be a live list.
#[no_mangle]
pub unsafe extern "C" fn lift_output_list(ptr: *const LiftList) {
    // SAFETY: forwarded contract.
    output_value(|out| unsafe { format_list_inline(out, ptr) });
}

/// Print a map as one output value.
///
/// # Safety
/// `ptr` must be a live map.
#[no_mangle]
pub unsafe extern "C" fn lift_output_map(ptr: *const LiftMap) {
    // SAFETY: forwarded contract.
    output_value(|out| unsafe { format_map_inline(out, ptr) });
}

/// Print a struct as one output value.
///
/// # Safety
/// `s` must be a live struct.
#[no_mangle]
pub unsafe extern "C" fn lift_output_struct(s: *const LiftStruct) {
    // SAFETY: forwarded contract.
    output_value(|out| unsafe { format_struct_inline(out, s) });
}
