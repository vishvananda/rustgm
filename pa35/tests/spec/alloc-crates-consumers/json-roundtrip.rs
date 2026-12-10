#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::Cell;
use core::fmt::{self, Write};
use serde_json::{Map, Value, from_str, from_value, json, to_string, to_value};

#[link(name = "c")]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn abort() -> !;
    fn malloc(size: usize) -> *mut u8;
    fn free(pointer: *mut u8);
    fn posix_memalign(out: *mut *mut u8, align: usize, size: usize) -> i32;
}

struct Heap {
    blocks: Cell<usize>,
    bytes: Cell<usize>,
}

unsafe impl Sync for Heap {}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut pointer = core::ptr::null_mut();
        if layout.align() <= 16 {
            pointer = unsafe { malloc(layout.size()) };
        } else if unsafe { posix_memalign(&mut pointer, layout.align(), layout.size()) } != 0 {
            pointer = core::ptr::null_mut();
        }
        if !pointer.is_null() {
            self.blocks.set(self.blocks.get() + 1);
            self.bytes.set(self.bytes.get() + layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.blocks.set(self.blocks.get() - 1);
        self.bytes.set(self.bytes.get() - layout.size());
        unsafe { free(pointer) }
    }
}

#[global_allocator]
static HEAP: Heap = Heap {
    blocks: Cell::new(0),
    bytes: Cell::new(0),
};

struct Out {
    buf: [u8; 256],
    len: usize,
}

impl Out {
    fn flush(&mut self) {
        let mut done = 0;
        while done < self.len {
            let n = unsafe { write(1, self.buf.as_ptr().add(done), self.len - done) };
            if n <= 0 {
                unsafe { abort() }
            }
            done += n as usize;
        }
        self.len = 0;
    }
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len == self.buf.len() {
                self.flush();
            }
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { abort() }
}

#[unsafe(no_mangle)]
pub extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    let mut out = Out {
        buf: [0; 256],
        len: 0,
    };
    let mut status = match run(&mut out) {
        Ok(()) => 0,
        Err(fmt::Error) => 1,
    };
    if writeln!(
        out,
        "heap: {} blocks, {} bytes live",
        HEAP.blocks.get(),
        HEAP.bytes.get()
    )
    .is_err()
    {
        status = 1;
    }
    out.flush();
    status
}

fn run(out: &mut Out) -> fmt::Result {
    let mut metrics: BTreeMap<String, Vec<Option<i64>>> = BTreeMap::new();
    metrics.insert("alpha".to_string(), alloc::vec![Some(1), None, Some(-99)]);
    metrics.insert("beta".to_string(), alloc::vec![Some(0), Some(i64::MAX)]);
    metrics.insert("gamma".to_string(), Vec::new());

    let as_value = to_value(&metrics).unwrap();
    let encoded = to_string(&as_value).unwrap();
    let reparsed: Value = from_str(&encoded).unwrap();
    let recovered: BTreeMap<String, Vec<Option<i64>>> = from_value(reparsed.clone()).unwrap();
    writeln!(
        out,
        "map_eq: {} val_eq: {}",
        metrics == recovered,
        as_value == reparsed
    )?;
    writeln!(out, "map_json: {encoded}")?;

    // Programmatic Map construction + pointer queries + canonical round-trip.
    let mut root = Map::new();
    for i in 0..8_u32 {
        let mut key = String::from("item_");
        let _ = write!(key, "{i}");
        root.insert(
            key,
            json!({
                "id": i,
                "square": i * i,
                "even": i % 2 == 0,
                "ratio": (f64::from(i) + 0.5) / 4.0,
                "nested": [i, i + 1, null]
            }),
        );
    }
    let doc = Value::Object(root);
    let wire1 = to_string(&doc).unwrap();
    let doc2: Value = from_str(&wire1).unwrap();
    let wire2 = to_string(&doc2).unwrap();
    writeln!(
        out,
        "doc_eq: {} wire_eq: {} len: {}",
        doc == doc2,
        wire1 == wire2,
        wire1.len()
    )?;
    writeln!(
        out,
        "ptr_id: {:?} ptr_nested: {:?}",
        doc2.pointer("/item_5/id"),
        doc2.pointer("/item_5/nested/1")
    )?;
    Ok(())
}
