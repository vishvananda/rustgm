#![allow(dead_code)]
#![cfg_attr(case_allow, allow(invalid_reference_casting))]
#![cfg_attr(case_warn, warn(invalid_reference_casting))]
#![cfg_attr(case_expect, expect(invalid_reference_casting))]
#![cfg_attr(case_forbid, forbid(invalid_reference_casting))]

#[cfg(any(case_store, case_allow, case_warn, case_expect, case_cap))]
pub fn check(x: &u32) {
    let p = { let r = x; r as *const u32 as *mut u32 };
    let q = p;
    unsafe { *q = 9; };
}

#[cfg(case_compound)]
pub fn check(x: &u32) {
    unsafe { *(x as *const u32 as *mut u32) += 1; };
}

#[cfg(case_forbid)]
#[allow(invalid_reference_casting)]
pub fn check() {}

#[cfg(case_borrow_mut)]
pub fn check(x: &u32) {
    let _ = unsafe { &mut *(x as *const u32 as *mut u32) };
}

#[cfg(case_raw_borrow_mut)]
pub fn check(x: &u32) {
    let _ = &raw mut *(x as *const u32 as *mut u32);
}

#[cfg(case_oversized)]
pub fn check() {
    let x = 7u8;
    let p = &x as *const u8 as *const u32;
    let _ = unsafe { &*p };
}

#[cfg(case_oversized_mut)]
pub fn check() {
    let mut x = 7u8;
    let p = &mut x as *mut u8 as *mut u32;
    unsafe { *p = 9; };
}

#[cfg(case_field_unknown)]
pub fn check() {
    let x = (7u8, 8u32);
    let p = &x.0 as *const u8 as *const u32;
    let _ = unsafe { &*p };
}

#[cfg(case_incoming_raw)]
pub fn check(p: *mut u32) {
    unsafe { *p = 9; };
}

#[cfg(case_incoming_shared)]
pub fn check(x: &u8) {
    let p = x as *const u8 as *const u32;
    let _ = unsafe { &*p };
}

#[cfg(case_good_mut)]
pub fn check(x: &mut u32) {
    let p = x as *mut u32;
    unsafe { *p = 9; };
}

#[cfg(case_not_written)]
pub fn check(x: &u32) {
    let p = x as *const u32 as *mut u32;
    let _ = unsafe { &*p };
}

#[cfg(case_field_write)]
pub fn check(x: &(u32, u32)) {
    let p = x as *const (u32, u32) as *mut (u32, u32);
    unsafe { (*p).0 = 9; };
}
