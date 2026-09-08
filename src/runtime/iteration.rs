//! Private iteration state. Interval traversal never computes cardinality or
//! expands a range, and reaches i64::MAX without wrapping.
#![warn(unsafe_op_in_unsafe_fn)]
use super::*;
use crate::sets::{IntSet, SetValue};

enum Cursor {
    List {
        list: *mut LiftList,
        position: usize,
    },
    Integers {
        set: IntSet,
        interval: usize,
        next: i128,
    },
}
pub struct LiftIterator {
    cursor: Cursor,
    current: i64,
    tag: i8,
}

/// # Safety
/// `source` is a live collection of `tag`.
pub unsafe extern "C" fn lift_iter_new(source: i64, tag: i8) -> *mut LiftIterator {
    let cursor = unsafe {
        match tag {
            TYPE_LIST => {
                lift_list_retain(source as *mut LiftList);
                Cursor::List {
                    list: source as *mut LiftList,
                    position: 0,
                }
            }
            TYPE_MAP => Cursor::List {
                list: lift_map_keys(source as *const LiftMap),
                position: 0,
            },
            TYPE_RANGE => {
                let r = &*(source as *const LiftRange);
                Cursor::Integers {
                    set: IntSet::interval(r.start, r.end),
                    interval: 0,
                    next: r.start as i128,
                }
            }
            TYPE_SET => match &(*(source as *const LiftSet)).value {
                SetValue::Int(s) => Cursor::Integers {
                    set: s.clone(),
                    interval: 0,
                    next: s.0.first().map_or(0, |p| p.0 as i128),
                },
                SetValue::Bool(s) => Cursor::List {
                    list: super::lists::new_list(
                        s.iter().map(|&b| i64::from(b)).collect(),
                        TYPE_BOOL,
                    ),
                    position: 0,
                },
                SetValue::Str(s) => Cursor::List {
                    list: super::lists::new_list(
                        s.iter()
                            .map(|s| super::strings::alloc_rc_string(s) as i64)
                            .collect(),
                        TYPE_STR,
                    ),
                    position: 0,
                },
            },
            _ => runtime_error("for requires a collection"),
        }
    };
    let tag = match &cursor {
        Cursor::List { list, .. } => unsafe { (**list).elem_type },
        _ => TYPE_INT,
    };
    Box::into_raw(Box::new(LiftIterator {
        cursor,
        current: 0,
        tag,
    }))
}

/// # Safety
/// `iter` is live and exclusively advanced by this call.
pub unsafe extern "C" fn lift_iter_next(iter: *mut LiftIterator) -> i8 {
    let iter = unsafe { &mut *iter };
    match &mut iter.cursor {
        Cursor::List { list, position } => {
            let xs = unsafe { &(**list).elements };
            let Some(&v) = xs.get(*position) else {
                return 0;
            };
            *position += 1;
            iter.current = v;
            1
        }
        Cursor::Integers {
            set,
            interval,
            next,
        } => {
            while let Some(&(lo, hi)) = set.0.get(*interval) {
                *next = (*next).max(lo as i128);
                if *next <= hi as i128 {
                    iter.current = *next as i64;
                    *next += 1;
                    return 1;
                }
                *interval += 1;
                *next = i64::MIN as i128;
            }
            0
        }
    }
}

/// # Safety
/// `iter` has just advanced successfully. The caller owns the returned value.
pub unsafe extern "C" fn lift_iter_value(iter: *const LiftIterator) -> i64 {
    let iter = unsafe { &*iter };
    unsafe {
        retain_heap_value(iter.current, iter.tag);
    }
    iter.current
}

/// # Safety
/// The caller owns `iter`, which is relinquished and must not be reused.
pub unsafe extern "C" fn lift_iter_release(iter: *mut LiftIterator) {
    let iter = unsafe { Box::from_raw(iter) };
    if let Cursor::List { list, .. } = iter.cursor {
        unsafe {
            lift_list_release(list);
        }
    }
}
