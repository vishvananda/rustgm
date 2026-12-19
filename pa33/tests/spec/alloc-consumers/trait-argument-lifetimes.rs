#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::fmt::{self, Write};

#[link(name = "c")]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn abort() -> !;
    fn malloc(size: usize) -> *mut u8;
    fn free(pointer: *mut u8);
    fn posix_memalign(out: *mut *mut u8, align: usize, size: usize) -> i32;
}

/// The global allocator: libc's heap plus a count of live blocks and bytes.
struct Heap {
    blocks: Cell<usize>,
    bytes: Cell<usize>,
}

// The consumers are single-threaded.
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
static HEAP: Heap = Heap { blocks: Cell::new(0), bytes: Cell::new(0) };

/// Buffered standard output through `core::fmt::Write` and libc `write`.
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
    let mut out = Out { buf: [0; 256], len: 0 };
    let mut status = match run(&mut out) {
        Ok(()) => 0,
        Err(fmt::Error) => 1,
    };
    // Everything `run` owned is dropped by now, so a leak or a double free shows here.
    if writeln!(out, "heap: {} blocks, {} bytes live", HEAP.blocks.get(), HEAP.bytes.get()).is_err() {
        status = 1;
    }
    out.flush();
    status
}

use alloc::borrow::Cow;
use alloc::string::String;

// document-features 0.2.12 `get_balanced` starts its result with
// `Cow::from("")` and later stores `Cow::from(line)` at the caller's
// lifetime. The literal is a `&'static str` passed for the trait input
// `&'a str` of `From`. An argument is a subtype of its parameter, so the
// literal only bounds the impl's lifetime from below and leaves it free to
// shorten to `'a`.
fn get_balanced<'a>(
    first_line: &'a str,
    lines: &mut impl Iterator<Item = &'a str>,
) -> Result<Cow<'a, str>, String> {
    let mut line = first_line;
    let mut result = Cow::from("");
    let mut level = 0;
    loop {
        for b in line.bytes() {
            match b {
                b'{' | b'[' => level += 1,
                b'}' | b']' if level == 0 => return Err("unbalanced source".into()),
                b'}' | b']' => level -= 1,
                _ => (),
            }
        }
        if result.len() == 0 {
            result = Cow::from(line);
        } else {
            *result.to_mut() += line;
        }
        if level == 0 {
            return Ok(result);
        }
        line = if let Some(l) = lines.next() {
            l
        } else {
            return Err("unbalanced source".into());
        };
    }
}

static ZERO: u8 = 0;

// `Option<T>: From<T>` first selected with `T = &'static u8`.
fn last_nonzero<'a>(values: &'a [u8]) -> Option<&'a u8> {
    let mut found = Option::from(&ZERO);
    for value in values {
        if *value > 0 {
            found = Option::from(value);
        }
    }
    found
}

// A local `From` impl for a concrete referent, called with the type
// argument left to inference.
struct View<'a, T: ?Sized>(&'a T);

impl<'a> From<&'a str> for View<'a, str> {
    fn from(value: &'a str) -> Self {
        View(value)
    }
}

fn last_word<'a>(text: &'a str) -> View<'a, str> {
    let mut view = View::from("none");
    for word in text.split(' ') {
        if !word.is_empty() {
            view = View::from(word);
        }
    }
    view
}

// A `'static` local through a fully qualified call.
fn qualified<'a>(text: &'a str) -> Cow<'a, str> {
    let empty: &'static str = "empty";
    let mut result = <Cow<'_, str> as From<&str>>::from(empty);
    if !text.is_empty() {
        result = <Cow<'_, str> as From<&str>>::from(text);
    }
    result
}

fn kind(value: &Cow<'_, str>) -> &'static str {
    match value {
        Cow::Borrowed(_) => "borrowed",
        Cow::Owned(_) => "owned",
    }
}

fn run(out: &mut Out) -> fmt::Result {
    let source = String::from("key = 1\nlist = [a, {b,\nc},\nd]\nbad = }\nopen = [\n");
    let mut lines = source.lines();
    while let Some(first) = lines.next() {
        match get_balanced(first, &mut lines) {
            Ok(value) => writeln!(out, "balanced {} {:?}", kind(&value), value)?,
            Err(error) => writeln!(out, "error {error}")?,
        }
    }
    let values = [0u8, 3, 0, 5, 0];
    writeln!(out, "nonzero {:?} {:?}", last_nonzero(&values), last_nonzero(&values[..1]))?;
    let text = String::from("alpha beta gamma");
    writeln!(out, "word {:?} {:?}", last_word(&text).0, last_word("").0)?;
    let owned = String::from("text");
    let used = qualified(&owned);
    let fallback = qualified("");
    writeln!(out, "qualified {} {:?} {} {:?}", kind(&used), used, kind(&fallback), fallback)?;
    Ok(())
}
