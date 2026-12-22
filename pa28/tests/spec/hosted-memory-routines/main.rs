// The copy, fill and comparison intrinsics: a length the unit does not
// unroll is the C library's `memcpy`, `memmove`, `memset` or `memcmp`
// of the bytes, which the backend expands in place when it finds the
// length constant; a small constant count is its loads and stores.
// Each named function below is one intrinsic, checked against the
// bytes' meaning over every alignment and length to 70 and both
// directions of overlap. Prints one checksum line.
#![feature(core_intrinsics)]
#![allow(internal_features)]
use std::intrinsics::{compare_bytes, copy, copy_nonoverlapping, raw_eq, write_bytes};

#[unsafe(no_mangle)]
pub unsafe fn copy_bytes(src: *const u8, dst: *mut u8, n: usize) {
    unsafe { copy_nonoverlapping(src, dst, n) }
}

#[unsafe(no_mangle)]
pub unsafe fn copy_words(src: *const u64, dst: *mut u64, n: usize) {
    unsafe { copy_nonoverlapping(src, dst, n) }
}

#[unsafe(no_mangle)]
pub unsafe fn copy_pair(src: *const u32, dst: *mut u32) {
    unsafe { copy_nonoverlapping(src, dst, 2) }
}

#[unsafe(no_mangle)]
pub unsafe fn copy_page(src: *const u8, dst: *mut u8) {
    unsafe { copy_nonoverlapping(src, dst, 4096) }
}

#[unsafe(no_mangle)]
pub unsafe fn move_bytes(src: *const u8, dst: *mut u8, n: usize) {
    unsafe { copy(src, dst, n) }
}

#[unsafe(no_mangle)]
pub unsafe fn fill_bytes(dst: *mut u8, byte: u8, n: usize) {
    unsafe { write_bytes(dst, byte, n) }
}

#[unsafe(no_mangle)]
pub unsafe fn fill_words(dst: *mut u32, byte: u8, n: usize) {
    unsafe { write_bytes(dst, byte, n) }
}

#[unsafe(no_mangle)]
pub unsafe fn order_bytes(a: *const u8, b: *const u8, n: usize) -> i32 {
    unsafe { compare_bytes(a, b, n) }
}

#[unsafe(no_mangle)]
pub fn same_block(a: &[u64; 40], b: &[u64; 40]) -> bool {
    unsafe { raw_eq(a, b) }
}

#[unsafe(no_mangle)]
pub fn same_pair(a: &[u32; 2], b: &[u32; 2]) -> bool {
    unsafe { raw_eq(a, b) }
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

struct Tally {
    sum: u64,
    wrong: u32,
}

impl Tally {
    fn check(&mut self, what: &str, got: &[u8], want: &[u8]) {
        for &byte in got {
            self.sum = self.sum.rotate_left(5) ^ byte as u64;
        }
        if got != want {
            if self.wrong < 8 {
                println!("{what}: {got:02x?} is not {want:02x?}");
            }
            self.wrong += 1;
        }
    }
}

const SPAN: usize = 96;

fn random(state: &mut u64) -> [u8; SPAN] {
    let mut bytes = [0u8; SPAN];
    for byte in &mut bytes {
        *byte = next(state) as u8;
    }
    bytes
}

fn main() {
    let mut tally = Tally { sum: 0, wrong: 0 };
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for n in 0..=70usize {
        for (from, to) in [(0usize, 0usize), (1, 3), (5, 2), (7, 9), (8, 16)] {
            let source = random(&mut state);
            // Disjoint copies.
            let (mut got, mut want) = ([0x55u8; SPAN], [0x55u8; SPAN]);
            unsafe { copy_bytes(source.as_ptr().add(from), got.as_mut_ptr().add(to), n) };
            want[to..to + n].copy_from_slice(&source[from..from + n]);
            tally.check("copy_bytes", &got, &want);
            // Overlapping moves, either direction.
            let (mut got, mut want) = (source, source);
            unsafe { move_bytes(got.as_ptr().add(from), got.as_mut_ptr().add(to), n) };
            for k in 0..n {
                want[to + k] = source[from + k];
            }
            tally.check("move_bytes", &got, &want);
            // Fills.
            let byte = next(&mut state) as u8;
            let (mut got, mut want) = (source, source);
            unsafe { fill_bytes(got.as_mut_ptr().add(to), byte, n) };
            want[to..to + n].fill(byte);
            tally.check("fill_bytes", &got, &want);
            // Comparisons: equal runs, then a difference at each place.
            let mut other = source;
            let equal = unsafe { order_bytes(source.as_ptr().add(from), other.as_ptr().add(from), n) };
            tally.check("order equal", &equal.signum().to_le_bytes(), &0i32.to_le_bytes());
            if n > 0 {
                let at = from + next(&mut state) as usize % n;
                other[at] = source[at].wrapping_add(1 + (next(&mut state) % 255) as u8);
                let got = unsafe { order_bytes(source.as_ptr().add(from), other.as_ptr().add(from), n) };
                let want = if source[at] < other[at] { -1i32 } else { 1 };
                tally.check("order", &got.signum().to_le_bytes(), &want.to_le_bytes());
            }
        }
    }
    // Words: the count is of elements.
    let mut words = [0u64; 12];
    for word in &mut words {
        *word = next(&mut state);
    }
    for n in 0..=8usize {
        let mut got = [0u64; 12];
        unsafe { copy_words(words.as_ptr().add(2), got.as_mut_ptr().add(1), n) };
        for k in 0..12 {
            let want = if (1..1 + n).contains(&k) { words[k + 1] } else { 0 };
            tally.check("copy_words", &got[k].to_le_bytes(), &want.to_le_bytes());
        }
        let mut got = [0x1111_1111u32; 12];
        unsafe { fill_words(got.as_mut_ptr().add(2), 0xa5, n) };
        for k in 0..12 {
            let want = if (2..2 + n).contains(&k) { 0xa5a5_a5a5u32 } else { 0x1111_1111 };
            tally.check("fill_words", &got[k].to_le_bytes(), &want.to_le_bytes());
        }
    }
    // Constant counts: a pair of words and a page.
    let (pair, mut got) = ([0x0102_0304u32, 0x0506_0708], [0u32; 2]);
    unsafe { copy_pair(pair.as_ptr(), got.as_mut_ptr()) };
    tally.check("copy_pair", &got[1].to_le_bytes(), &pair[1].to_le_bytes());
    tally.check("copy_pair", &got[0].to_le_bytes(), &pair[0].to_le_bytes());
    let mut page = vec![0u8; 4096];
    for byte in &mut page {
        *byte = next(&mut state) as u8;
    }
    let mut copied = vec![0u8; 4096];
    unsafe { copy_page(page.as_ptr(), copied.as_mut_ptr()) };
    tally.check("copy_page", &copied, &page);
    // Whole-object equality.
    let mut block = [0u64; 40];
    for word in &mut block {
        *word = next(&mut state);
    }
    let mut other = block;
    tally.check("same_block", &[same_block(&block, &other) as u8], &[1]);
    for at in [0usize, 17, 39] {
        other[at] ^= 1 << (at % 64);
        tally.check("same_block", &[same_block(&block, &other) as u8], &[0]);
        other[at] = block[at];
    }
    tally.check("same_pair", &[same_pair(&[1, 2], &[1, 2]) as u8], &[1]);
    tally.check("same_pair", &[same_pair(&[1, 2], &[1, 3]) as u8], &[0]);
    println!("memory routines: checksum {:016x}, {} wrong", tally.sum, tally.wrong);
    if tally.wrong != 0 {
        std::process::exit(1);
    }
}
