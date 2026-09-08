//! The runtime functions compiled code calls, as an enum: each variant knows
//! its symbol name and signature. [`declare_runtime_functions`] declares them
//! all in the module once; a function imports the ones it actually calls
//! lazily (see `FnCtx::rt`). `src/compiler.rs` maps every variant to the
//! address of its Rust implementation when the JIT is created.

use crate::semantic::CompileError;
use crate::syntax::Span;
use cranelift::prelude::*;
use cranelift_module::{FuncId, Linkage, Module};
use std::os::raw::c_char;

/// Value kinds used in runtime signatures.
#[derive(Clone, Copy)]
enum Kind {
    P,
    I64,
    I8,
    F64,
}

impl Kind {
    fn ty(self, pointer_type: Type) -> Type {
        match self {
            Kind::P => pointer_type,
            Kind::I64 => types::I64,
            Kind::I8 => types::I8,
            Kind::F64 => types::F64,
        }
    }
}

macro_rules! runtime_functions {
    ($( $variant:ident => $name:literal ( $($param:ident),* ) $(-> $ret:ident)? ; )*) => {
        /// A runtime function compiled code may call.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Rt {
            $($variant,)*
        }

        impl Rt {
            /// Every runtime function, in declaration order.
            pub(crate) const ALL: &'static [Rt] = &[$(Rt::$variant,)*];

            /// The exported symbol name.
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Rt::$variant => $name,)*
                }
            }

            /// Parameter types and (optional) return type.
            fn signature(self, pointer_type: Type) -> (Vec<Type>, Option<Type>) {
                match self {
                    $(Rt::$variant => (
                        vec![$(Kind::$param.ty(pointer_type)),*],
                        None $(.or(Some(Kind::$ret.ty(pointer_type))))?,
                    ),)*
                }
            }
        }
    };
}

runtime_functions! {
    OutputInt => "lift_output_int"(I64);
    OutputFloat => "lift_output_float"(F64);
    OutputBool => "lift_output_bool"(I8);
    OutputStr => "lift_output_str"(P);
    OutputText => "lift_output_text"(P);
    OutputNewline => "lift_output_newline"();
    OutputList => "lift_output_list"(P);
    OutputMap => "lift_output_map"(P);
    OutputRange => "lift_output_range"(P);
    OutputStruct => "lift_output_struct"(P);

    StrConcat => "lift_str_concat"(P, P) -> P;
    StrEq => "lift_str_eq"(P, P) -> I8;
    StrLen => "lift_str_len"(P) -> I64;
    StrUpper => "lift_str_upper"(P) -> P;
    StrLower => "lift_str_lower"(P) -> P;
    StrSubstring => "lift_str_substring"(P, I64, I64) -> P;
    StrContains => "lift_str_contains"(P, P) -> I8;
    StrTrim => "lift_str_trim"(P) -> P;
    StrSplit => "lift_str_split"(P, P) -> P;
    StrReplace => "lift_str_replace"(P, P, P) -> P;
    StrStartsWith => "lift_str_starts_with"(P, P) -> I8;
    StrEndsWith => "lift_str_ends_with"(P, P) -> I8;
    StrIsEmpty => "lift_str_is_empty"(P) -> I8;
    StrRetain => "lift_str_retain"(P);
    StrRelease => "lift_str_release"(P);

    ListNew => "lift_list_new"(I64, I8) -> P;
    ListSet => "lift_list_set"(P, I64, I64);
    ListGet => "lift_list_get"(P, I64) -> I64;
    ListLen => "lift_list_len"(P) -> I64;
    ListAppend => "lift_list_append"(P, I64) -> P;
    ListConcat => "lift_list_concat"(P, P) -> P;
    ListUpdated => "lift_list_updated"(P, I64, I64) -> P;
    MapWith => "lift_map_with"(P, I64, I64) -> P;
    MapWithout => "lift_map_without"(P, I64) -> P;
    ListFirst => "lift_list_first"(P) -> I64;
    ListLast => "lift_list_last"(P) -> I64;
    ListContains => "lift_list_contains"(P, I64) -> I8;
    ListSlice => "lift_list_slice"(P, I64, I64) -> P;
    ListReverse => "lift_list_reverse"(P) -> P;
    ListJoin => "lift_list_join"(P, P) -> P;
    ListIsEmpty => "lift_list_is_empty"(P) -> I8;
    ListEq => "lift_list_eq"(P, P) -> I8;
    ListRetain => "lift_list_retain"(P);
    ListRelease => "lift_list_release"(P);

    MapNew => "lift_map_new"(I64, I8, I8) -> P;
    MapSet => "lift_map_set"(P, I64, I64);
    MapGet => "lift_map_get"(P, I64) -> I64;
    MapLen => "lift_map_len"(P) -> I64;
    MapKeys => "lift_map_keys"(P) -> P;
    MapValues => "lift_map_values"(P) -> P;
    MapContainsKey => "lift_map_contains_key"(P, I64) -> I8;
    MapIsEmpty => "lift_map_is_empty"(P) -> I8;
    MapEq => "lift_map_eq"(P, P) -> I8;
    MapRetain => "lift_map_retain"(P);
    MapRelease => "lift_map_release"(P);

    RangeNew => "lift_range_new"(I64, I64) -> P;
    SetFrom => "lift_set_from"(I64, I8) -> P;
    IterNew => "lift_iter_new"(I64, I8) -> P;
    IterNext => "lift_iter_next"(P) -> I8;
    IterValue => "lift_iter_value"(P) -> I64;
    IterRelease => "lift_iter_release"(P);
    SetAlgebra => "lift_set_algebra"(P, P, I8) -> P;
    SetSubset => "lift_set_subset"(P, P) -> I8;
    SetContains => "lift_set_contains"(P, I64) -> I8;
    SetEq => "lift_set_eq"(P, P) -> I8;
    SetLen => "lift_set_len"(P) -> I64;
    SetRetain => "lift_set_retain"(P);
    SetRelease => "lift_set_release"(P);
    OutputSet => "lift_output_set"(P);
    RangeEq => "lift_range_eq"(P, P) -> I8;
    RangeRetain => "lift_range_retain"(P);
    RangeRelease => "lift_range_release"(P);

    StructNew => "lift_struct_new"(P) -> P;
    StructSetField => "lift_struct_set_field"(P, I64, I64);
    StructGetField => "lift_struct_get_field"(P, I64) -> I64;
    StructIsType => "lift_struct_is_type"(P, P) -> I8;
    StructEq => "lift_struct_eq"(P, P) -> I8;
    StructRetain => "lift_struct_retain"(P);
    StructRelease => "lift_struct_release"(P);

    ClosureNew => "lift_closure_new"(I64, I64) -> P;
    ClosureSetCapture => "lift_closure_set_capture"(P, I64, I64, I8);
    ClosureGetCapture => "lift_closure_get_capture"(P, I64) -> I64;
    ClosureGetFn => "lift_closure_get_fn"(P) -> I64;
    ClosureRetain => "lift_closure_retain"(P);
    ClosureRelease => "lift_closure_release"(P);

    RuntimeError => "lift_runtime_error"(P);
}

/// Declare every runtime function as an import of `module`; the result is
/// indexed by `Rt as usize`.
pub(super) fn declare_runtime_functions<M: Module>(
    module: &mut M,
) -> Result<Vec<FuncId>, CompileError> {
    let pointer_type = module.target_config().pointer_type();
    Rt::ALL
        .iter()
        .map(|&rt| {
            let (params, ret) = rt.signature(pointer_type);
            let mut sig = module.make_signature();
            sig.params.extend(params.into_iter().map(AbiParam::new));
            sig.returns.extend(ret.map(AbiParam::new));
            module
                .declare_function(rt.name(), Linkage::Import, &sig)
                .map_err(|e| {
                    CompileError::codegen(
                        &format!("cannot declare runtime function {}: {e}", rt.name()),
                        Span::NONE,
                    )
                })
        })
        .collect()
}

/// Report a runtime error raised by compiled code (a NUL-terminated message)
/// and terminate the process with status 1, like every other runtime error.
///
/// # Safety
/// `msg` must point at a NUL-terminated byte string that outlives the call;
/// codegen passes the address of a static message.
pub(crate) unsafe extern "C" fn lift_runtime_error(msg: *const c_char) -> ! {
    let message = if msg.is_null() {
        "internal error: runtime error without a message".to_string()
    } else {
        // SAFETY: NUL-terminated static message (contract).
        unsafe { std::ffi::CStr::from_ptr(msg) }
            .to_string_lossy()
            .into_owned()
    };
    crate::runtime::runtime_error(&message)
}
