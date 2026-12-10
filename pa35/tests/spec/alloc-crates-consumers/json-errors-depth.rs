#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::fmt::{self, Write};
use serde_json::{Deserializer, Value, from_str};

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

fn nested_arrays(depth: usize) -> String {
    let mut s = String::with_capacity(depth * 2);
    for _ in 0..depth {
        s.push('[');
    }
    for _ in 0..depth {
        s.push(']');
    }
    s
}

fn nested_objects(depth: usize) -> String {
    let mut s = String::with_capacity(depth * 6 + 4);
    for _ in 0..depth {
        s.push_str("{\"a\":");
    }
    s.push_str("null");
    for _ in 0..depth {
        s.push('}');
    }
    s
}

fn run(out: &mut Out) -> fmt::Result {
    // Error classification and line/column reporting.
    for (label, input) in [
        ("empty", ""),
        ("eof_array", "[1, 2"),
        ("trailing", "{\"a\":1} extra"),
        ("syntax_multiline", "{\n  \"a\": 1,\n  \"b\": ]\n}"),
    ] {
        let err = from_str::<Value>(input).unwrap_err();
        writeln!(
            out,
            "{label}: syntax={} eof={} data={} line={} col={}",
            err.is_syntax(),
            err.is_eof(),
            err.is_data(),
            err.line(),
            err.column()
        )?;
    }

    let type_err = from_str::<Vec<i32>>("[1, \"two\", 3]").unwrap_err();
    writeln!(
        out,
        "type_mismatch: syntax={} eof={} data={} line={} col={}",
        type_err.is_syntax(),
        type_err.is_eof(),
        type_err.is_data(),
        type_err.line(),
        type_err.column()
    )?;

    // Recursion depth boundary (serde_json default limit is 128).
    for depth in [64, 128, 129, 200] {
        let arr_ok = from_str::<Value>(&nested_arrays(depth)).is_ok();
        let obj_ok = from_str::<Value>(&nested_objects(depth)).is_ok();
        writeln!(out, "depth[{depth}]: arr_ok={arr_ok} obj_ok={obj_ok}")?;
    }

    // StreamDeserializer over multiple concatenated values.
    let stream_input = "1 true \"three\" [4,5] {\"k\":6}";
    let stream = Deserializer::from_str(stream_input).into_iter::<Value>();
    let mut items = Vec::new();
    for item in stream {
        items.push(item.unwrap());
    }
    writeln!(out, "stream_count: {}", items.len())?;
    for (i, item) in items.iter().enumerate() {
        writeln!(out, "stream[{i}]: {item}")?;
    }
    Ok(())
}
