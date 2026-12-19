#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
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

struct Tag(usize);

// Only a `'static` string converts.
impl From<&'static str> for Tag {
    fn from(value: &'static str) -> Tag {
        Tag(value.len())
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let literal = Tag::from("text");
    let local = String::from("text");
    let tag = Tag::from(local.as_str());
    (literal.0 + tag.0) as i32
}
