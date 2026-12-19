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

fn keep(value: Cow<'static, str>) -> usize {
    value.len()
}

// A later use that needs `'static` still bounds the shortened lifetime
// from above, so the caller's borrow escapes.
fn demand<'a>(text: &'a str) -> usize {
    let mut result = Cow::from("");
    if result.is_empty() {
        result = Cow::from(text);
    }
    keep(result)
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let text = String::from("text");
    demand(&text) as i32
}
