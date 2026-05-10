// LiftRange — runtime representation of integer ranges (start..end).

/// Runtime representation of a range.
#[repr(C)]
pub struct LiftRange {
    pub refcount: i64,
    pub(crate) start: i64,
    pub(crate) end: i64,
}

#[no_mangle]
pub unsafe extern "C" fn lift_range_new(start: i64, end: i64) -> *mut LiftRange {
    let range = Box::new(LiftRange {
        refcount: 1,
        start,
        end,
    });
    Box::into_raw(range)
}

#[no_mangle]
pub unsafe extern "C" fn lift_range_start(range: *const LiftRange) -> i64 {
    if range.is_null() {
        return 0;
    }
    (*range).start
}

#[no_mangle]
pub unsafe extern "C" fn lift_range_end(range: *const LiftRange) -> i64 {
    if range.is_null() {
        return 0;
    }
    (*range).end
}

#[no_mangle]
pub unsafe extern "C" fn lift_range_free(range: *mut LiftRange) {
    lift_range_release(range);
}

#[no_mangle]
pub unsafe extern "C" fn lift_range_retain(range: *mut LiftRange) {
    if range.is_null() {
        return;
    }
    (*range).refcount += 1;
}

#[no_mangle]
pub unsafe extern "C" fn lift_range_release(range: *mut LiftRange) {
    if range.is_null() {
        return;
    }
    (*range).refcount -= 1;
    if (*range).refcount <= 0 {
        let _ = Box::from_raw(range);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lift_output_range(range: *const LiftRange) {
    if range.is_null() {
        print!("null ");
        return;
    }
    let range_ref = &*range;
    print!("{}..{} ", range_ref.start, range_ref.end);
}
