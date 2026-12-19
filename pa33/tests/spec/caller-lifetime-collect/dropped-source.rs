#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use alloc::vec;
use alloc::vec::Vec;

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
struct Item<'a>(&'a u8);
struct Held<'a>(&'a u8);

impl<'a> From<Item<'a>> for Held<'a> {
    fn from(item: Item<'a>) -> Self {
        Held(item.0)
    }
}

// The collected values still borrow `local` after its scope ends.
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let held: Vec<Held<'_>>;
    {
        let local = 9u8;
        held = vec![Item(&local)].into_iter().map(Into::into).collect();
    }
    i32::from(*held[0].0)
}
