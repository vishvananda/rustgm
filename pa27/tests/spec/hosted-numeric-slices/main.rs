use std::{ptr, slice};

enum Never {}

// The byte extent is zero in all three cases. The lengths differ.
const RAW: *const [u32] = ptr::slice_from_raw_parts(16 as *const u32, 0);
static EMPTY: &[u32] = unsafe { &*RAW };
const UNITS: &[()] = unsafe { slice::from_raw_parts(32 as *const (), 5) };
const COUNT: usize = UNITS.len();
const ARRAY: &[(); 7] = unsafe { &*(80 as *const [(); 7]) };
const IMPLICIT: &[()] = ARRAY;
const EXPLICIT: &[()] = ARRAY as &[()];
const LENGTHS: (usize, usize) = (IMPLICIT.len(), EXPLICIT.len());
const NONE: &[Never] = unsafe { slice::from_raw_parts(48 as *const Never, 0) };

const fn mutable() -> (*mut u16, usize) {
    let view = unsafe { slice::from_raw_parts_mut(64 as *mut u16, 0) };
    (view.as_mut_ptr(), view.len())
}
const MUTABLE: (*mut u16, usize) = mutable();

#[cfg(reject_null)]
const _: &[u16] = unsafe { slice::from_raw_parts(ptr::null(), 0) };
#[cfg(reject_alignment)]
const _: &[u16] = unsafe { slice::from_raw_parts(3 as *const u16, 0) };
#[cfg(reject_bytes)]
const _: &[u16] = unsafe { slice::from_raw_parts(16 as *const u16, 1) };
#[cfg(reject_element)]
const _: &[Never] = unsafe { slice::from_raw_parts(48 as *const Never, 1) };

fn main() {
    assert_eq!((EMPTY.as_ptr() as usize, EMPTY.len()), (16, 0));
    assert_eq!((UNITS.as_ptr() as usize, COUNT), (32, 5));
    assert_eq!(LENGTHS, (7, 7));
    assert_eq!((IMPLICIT.as_ptr() as usize, EXPLICIT.len()), (80, 7));
    assert_eq!((NONE.as_ptr() as usize, NONE.len()), (48, 0));
    assert_eq!((MUTABLE.0 as usize, MUTABLE.1), (64, 0));
    println!("{} {} {}", EMPTY.len(), COUNT, MUTABLE.0 as usize);
}
