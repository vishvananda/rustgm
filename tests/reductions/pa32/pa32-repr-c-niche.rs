#![no_std]
use core::mem::size_of;
use core::ptr::NonNull;

#[repr(C)]
struct Bytes {
    ptr: NonNull<u8>,
    len: u32,
}

#[repr(C)]
struct Raw {
    ptr: *mut u8,
    len: u32,
}

const _: () = assert!(size_of::<Option<Bytes>>() == 16);
const _: () = assert!(size_of::<Option<Raw>>() == 24);

#[unsafe(no_mangle)]
pub extern "C" fn length(ptr: *mut u8, len: u32) -> u32 {
    let item = NonNull::new(ptr).map(|ptr| Bytes { ptr, len });
    match item {
        Some(bytes) => bytes.len,
        None => 0,
    }
}
