#![no_std]
#![no_main]

extern crate alloc;
use alloc::vec::Vec;

use alloc::alloc::{GlobalAlloc, Layout};

#[link(name = "c")]
unsafe extern "C" {
    fn malloc(size: usize) -> *mut u8;
    fn free(pointer: *mut u8);
}

struct Heap;

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { malloc(layout.size()) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, _: Layout) {
        unsafe { free(pointer) }
    }
}

#[global_allocator]
static HEAP: Heap = Heap;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

fn count<T>() -> usize {
    const { let v: Vec<T> = Vec::new(); core::mem::forget(v); size_of::<T>() }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    count::<u8>() as i32 - 1
}
