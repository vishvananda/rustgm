use std::ffi::CStr;
use std::{ptr, slice, str};

// A slice built from raw parts takes its length from the length argument,
// even when its data pointer starts a longer allocation.
const SHORT: &[u8] = unsafe { slice::from_raw_parts(b"hello\0".as_ptr(), 5) };
const SHORT_LEN: usize = SHORT.len();
const SHORT_LAST: u8 = SHORT[4];
const SHORT_SHAPE: usize = match SHORT {
    [_, _, _, _, _] => 5,
    [_, _, _, _, _, _] => 6,
    _ => 0,
};
const LAST: u8 = match SHORT {
    [.., last] => *last,
    [] => 0,
};

// The raw slice pointer keeps the length through a reborrow.
const RAW: *const [u8] = ptr::slice_from_raw_parts(b"hello\0".as_ptr(), 4);
const RAW_LEN: usize = unsafe { (&*RAW).len() };

static DIGITS: [u8; 6] = [1, 2, 3, 4, 5, 0];
static PREFIX: &[u8] = unsafe { slice::from_raw_parts(DIGITS.as_ptr(), 5) };

// An offset data pointer selects a window inside the array.
const WINDOW: &[u8] = unsafe { slice::from_raw_parts(DIGITS.as_ptr().add(1), 3) };
const WINDOW_LEN: usize = WINDOW.len();
const WINDOW_ENDS: u8 = match WINDOW {
    [first, _, last] => *first * 10 + *last,
    _ => 0,
};

const TEXT: &str = unsafe { str::from_utf8_unchecked(slice::from_raw_parts("hello!".as_ptr(), 5)) };
const TEXT_LEN: usize = TEXT.len();
const TEXT_SHAPE: bool = matches!(TEXT.as_bytes(), [b'h', .., b'o']);
const RAW_TEXT: &str = unsafe { &*(ptr::slice_from_raw_parts("hello!".as_ptr(), 4) as *const str) };
const RAW_TEXT_LEN: usize = RAW_TEXT.len();

// CStr::to_bytes drops the terminating nul with from_raw_parts.
const HELLO: &CStr = unsafe { CStr::from_bytes_with_nul_unchecked(b"hello\0") };
const BYTES: &[u8] = HELLO.to_bytes();

const fn shortened_mut() -> (usize, u8) {
    let mut storage = [1u8, 2, 3, 4];
    let view = unsafe { slice::from_raw_parts_mut(storage.as_mut_ptr(), 2) };
    view[1] = 9;
    (view.len(), storage[1] + storage[2])
}
const MUTATED: (usize, u8) = shortened_mut();

// Indexing past the length fails even inside the allocation.
#[cfg(reject_index)]
const _: u8 = SHORT[5];

// A published reference must stay inside its allocation.
#[cfg(reject_long)]
const _: &[u8] = unsafe { slice::from_raw_parts(b"hello\0".as_ptr(), 7) };

#[cfg(reject_window)]
const _: &[u8] = unsafe { slice::from_raw_parts(DIGITS.as_ptr().add(4), 3) };

fn main() {
    println!(
        "{} {} {} {} {} {:?}",
        SHORT.len(),
        SHORT_LEN,
        SHORT_LAST,
        SHORT_SHAPE,
        LAST,
        SHORT
    );
    println!("{} {} {:?}", RAW.len(), RAW_LEN, PREFIX);
    println!("{:?} {} {}", WINDOW, WINDOW_LEN, WINDOW_ENDS);
    println!("{} {} {} {}", TEXT, TEXT.len(), TEXT_LEN, TEXT_SHAPE);
    println!("{} {}", RAW_TEXT, RAW_TEXT_LEN);
    println!("{:?} {} {:?}", BYTES, HELLO.count_bytes(), HELLO.to_str());
    println!("{} {}", MUTATED.0, MUTATED.1);
}
