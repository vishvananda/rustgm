#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::fmt::{self, Write};
use serde_json::{Value, from_str, to_string};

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
    // Integer boundaries through itoa + serde_json.
    let ints = [i64::MIN, -1_000_000_000_000, -1, 0, 1, i64::MAX];
    writeln!(out, "i64s: {}", to_string(&ints).unwrap())?;
    let uints = [0_u64, 1, u64::MAX / 2, u64::MAX];
    writeln!(out, "u64s: {}", to_string(&uints).unwrap())?;
    let parsed_max: u64 = from_str("18446744073709551615").unwrap();
    let parsed_min: i64 = from_str("-9223372036854775808").unwrap();
    writeln!(out, "parsed_bounds: {parsed_min} {parsed_max}")?;

    // Float formatting and parsing through zmij + serde_json.
    let floats: [f64; 10] = [
        0.0,
        -0.0,
        1.0,
        -1.5,
        0.1,
        3.141592653589793,
        1e-100,
        1e100,
        f64::MIN_POSITIVE,
        1.7976931348623157e308,
    ];
    let encoded_floats = to_string(&floats).unwrap();
    writeln!(out, "floats: {encoded_floats}")?;
    let decoded_floats: Vec<f64> = from_str(&encoded_floats).unwrap();
    let exact = floats
        .iter()
        .zip(decoded_floats.iter())
        .all(|(a, b)| a.to_bits() == b.to_bits());
    writeln!(out, "floats_bit_exact: {exact}")?;

    // Non-finite floats serialize to JSON null.
    writeln!(
        out,
        "nonfinite: {} {} {}",
        to_string(&f64::NAN).unwrap(),
        to_string(&f64::INFINITY).unwrap(),
        to_string(&f64::NEG_INFINITY).unwrap()
    )?;

    // String escapes, UTF-16 surrogate pairs, and long strings exercising memchr.
    let escaped = r#""quote:\" slash:\\ solidus:\/ bs:\b ff:\f nl:\n cr:\r tab:\t bmp:\u03B1 pair:\uD83D\uDE00""#;
    let decoded_str: String = from_str(escaped).unwrap();
    let reencoded = to_string(&decoded_str).unwrap();
    writeln!(
        out,
        "escaped_len: {} reencoded: {reencoded}",
        decoded_str.len()
    )?;

    let mut long = String::new();
    for i in 0..80 {
        let _ = write!(long, "chunk{i:02}_abcdef_");
    }
    long.push('"');
    long.push_str("tail\\end\n");
    let long_json = to_string(&long).unwrap();
    let long_back: String = from_str(&long_json).unwrap();
    writeln!(
        out,
        "long_eq: {} len: {}",
        long == long_back,
        long_back.len()
    )?;

    // Reject lone surrogates and unescaped control characters.
    for (label, bad) in [
        ("lone_high", r#""\uD800""#),
        ("lone_low", r#""\uDC00""#),
        ("ctrl", "\"a\nb\""),
        ("leading_zero", "01"),
    ] {
        let res: Result<Value, _> = from_str(bad);
        writeln!(out, "bad_{label}: is_err={}", res.is_err())?;
    }
    Ok(())
}
