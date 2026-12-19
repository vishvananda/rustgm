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

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

// time-macros 0.2.27 owns its parsed format items in
// `impl<'a> From<Box<[Item<'a>]>> for OwnedFormatItem` with
// `items.into_vec().into_iter().map(Into::into).collect()`. The mapped
// function `<Item<'a> as Into<_>>::into` is a trait method at the impl's
// lifetime. Collecting through it selects alloc's in-place `from_iter`,
// whose inline constant chooses in-place reuse or a fresh allocation from
// the two layouts. Lifetimes play no part in that choice.
#[derive(Clone, Copy)]
struct Item<'a>(&'a u8);

// A smaller alignment than `Item`: the result is a fresh allocation.
struct Byte(u8);

// The layout of `Item`: the source buffer is reused.
struct Word(usize);

impl From<Item<'_>> for Byte {
    fn from(item: Item<'_>) -> Self {
        Byte(*item.0)
    }
}

impl From<Item<'_>> for Word {
    fn from(item: Item<'_>) -> Self {
        Word(usize::from(*item.0) * 10)
    }
}

struct Bytes(Vec<Byte>);

impl<'a> From<Box<[Item<'a>]>> for Bytes {
    fn from(items: Box<[Item<'a>]>) -> Self {
        Bytes(items.into_vec().into_iter().map(Into::into).collect())
    }
}

// Each path from a function with a named lifetime, reporting whether the
// result kept the source buffer.
fn words<'a>(items: Vec<Item<'a>>) -> (Vec<Word>, bool) {
    let source = items.as_ptr() as usize;
    let words: Vec<Word> = items.into_iter().map(Into::into).collect();
    let reused = words.as_ptr() as usize == source;
    (words, reused)
}

fn bytes<'a>(items: Vec<Item<'a>>) -> (Vec<Byte>, bool) {
    let source = items.as_ptr() as usize;
    let bytes: Vec<Byte> = items.into_iter().map(Into::into).collect();
    let reused = bytes.as_ptr() as usize == source;
    (bytes, reused)
}

// The annotation on collect is the only source of P at Runner::new.
// The result borrows the caller's evaluator across every call of map.
trait Position {
    type View;
    type Action;
}

trait Evaluate<V> {}

struct Runner<'a, P: Position, E> {
    actions: Vec<P::Action>,
    evaluator: &'a E,
    history: u32,
}

impl<'a, P: Position, E: Evaluate<P::View>> Runner<'a, P, E> {
    fn new(evaluator: &'a E) -> Self {
        Self { actions: Vec::new(), evaluator, history: 0 }
    }

    fn remember(&mut self, history: &[u32]) {
        self.history = history.iter().sum();
    }
}

fn collect_runners<'a, P: Position, E: Evaluate<P::View>>(
    worlds: &[P],
    evaluator: &'a E,
    histories: &[Vec<u32>],
) -> Vec<Runner<'a, P, E>> {
    let runners: Vec<Runner<'_, P, E>> = worlds
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let mut runner = Runner::new(evaluator);
            if let Some(history) = histories.get(index) {
                runner.remember(history);
            }
            runner
        })
        .collect();
    runners
}

impl Position for u8 {
    type View = u32;
    type Action = u16;
}

impl Evaluate<u32> for u32 {}

fn run(out: &mut Out) -> fmt::Result {
    let evaluator = 17u32;
    let mut runners = collect_runners(&[0u8, 1], &evaluator, &[vec![23, 19]]);
    runners[0].actions.push(3);
    writeln!(out, "runners {} {} {} {}", runners[0].actions[0], *runners[1].evaluator,
             runners[0].history, runners[1].history)?;
    let values = [3u8, 1, 4];
    let items: Box<[Item<'_>]> = vec![Item(&values[0]), Item(&values[1]), Item(&values[2])].into();
    let owned = Bytes::from(items);
    write!(out, "owned")?;
    for byte in &owned.0 {
        write!(out, " {}", byte.0)?;
    }
    writeln!(out)?;

    let (words, reused) = words(vec![Item(&values[2]), Item(&values[0])]);
    writeln!(out, "words {} {} reused {}", words[0].0, words[1].0, reused)?;

    let (bytes, reused) = bytes(vec![Item(&values[1]), Item(&values[2])]);
    writeln!(out, "bytes {} {} reused {}", bytes[0].0, bytes[1].0, reused)?;

    // Directly over a local borrow.
    let local = 9u8;
    let direct: Vec<Word> = vec![Item(&local)].into_iter().map(Into::into).collect();
    writeln!(out, "direct {} of {}", direct[0].0, direct.len())?;
    Ok(())
}
