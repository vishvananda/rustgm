#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use alloc::borrow::Cow;
use alloc::string::String;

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

// The fresh lifetime still has the later borrow of a local as a lower
// bound, so the result cannot be returned.
fn escape<'a>(text: &'a str) -> Cow<'a, str> {
    let local = String::from(text);
    let mut result = Cow::from("");
    if result.is_empty() {
        result = Cow::from(local.as_str());
    }
    result
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    escape("text").len() as i32
}
