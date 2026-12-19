use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

union Bits {
    integer: u32,
    bytes: [u8; 4],
}

union Word {
    pointer: *const u8,
    number: usize,
}

// SAFETY: the shared word is never written.
unsafe impl Sync for Word {}

struct Counter {
    hits: Cell<u32>,
}

// SAFETY: the counter is only used by the main thread.
unsafe impl Sync for Counter {}

static BITS: Bits = Bits {
    integer: 0x0403_0201,
};
static WORD: Word = Word { number: 7 };
static mut SPARE: Word = Word {
    pointer: std::ptr::null(),
};
static COUNTER: Counter = Counter { hits: Cell::new(1) };
static TOTAL: AtomicU32 = AtomicU32::new(2);
static NAMES: Mutex<Vec<&str>> = Mutex::new(Vec::new());

#[cfg(reject_union)]
union Raw {
    pointer: *const u8,
    number: usize,
}

#[cfg(reject_union)]
static RAW: Raw = Raw { number: 0 };

#[cfg(reject_cell)]
static CELL: Cell<u8> = Cell::new(0);

#[cfg(reject_nested)]
#[derive(Clone, Copy)]
struct Words {
    pointer: *const u8,
    length: usize,
}

#[cfg(reject_nested)]
union Slot {
    words: Words,
    number: usize,
}

#[cfg(reject_nested)]
static SLOT: Slot = Slot { number: 0 };

fn main() {
    COUNTER.hits.set(COUNTER.hits.get() + 2);
    TOTAL.fetch_add(3, Ordering::Relaxed);
    NAMES.lock().unwrap().push("union");
    let spare = unsafe { SPARE.pointer.is_null() };
    println!("{:?} {} {spare}", unsafe { BITS.bytes }, unsafe {
        WORD.number
    });
    println!(
        "{} {} {:?}",
        COUNTER.hits.get(),
        TOTAL.load(Ordering::Relaxed),
        NAMES.lock().unwrap()
    );
}
