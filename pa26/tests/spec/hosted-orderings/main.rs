//! Three-way comparisons of scalars and the tests made of them.
use std::cmp::{Ordering, Reverse};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(u8)]
enum Edition {
    A,
    B,
    C,
    D,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Key {
    major: u32,
    minor: i16,
    last: bool,
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_enum(a: Edition) -> bool {
    a < Edition::C
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_signed(a: i32, b: i32) -> [bool; 6] {
    let o = a.cmp(&b);
    [o.is_lt(), o.is_le(), o.is_eq(), o.is_ne(), o.is_ge(), o.is_gt()]
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_unsigned(a: u32, b: u32) -> [bool; 6] {
    let o = a.cmp(&b);
    [o.is_lt(), o.is_le(), o.is_eq(), o.is_ne(), o.is_ge(), o.is_gt()]
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_wide(a: i128, b: i128) -> Ordering {
    a.cmp(&b)
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_char(a: char, b: char) -> Ordering {
    a.cmp(&b)
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_bool(a: bool, b: bool) -> Ordering {
    a.cmp(&b)
}

/// The tag itself is seen: as a number, through memory and in an `Option`.
#[unsafe(no_mangle)]
#[inline(never)]
fn o_tag(a: u8, b: u8, out: &mut [Ordering; 2]) -> i32 {
    let o = a.cmp(&b);
    out[0] = o;
    out[1] = o.reverse();
    o as i32 * 10 + a.partial_cmp(&b).map_or(7, |o| o as i32)
}

#[unsafe(no_mangle)]
#[inline(never)]
fn o_match(a: i64, b: i64) -> u32 {
    match a.cmp(&b) {
        Ordering::Less => 5,
        Ordering::Equal => 9,
        Ordering::Greater => 11,
    }
}

const FIRST: Ordering = Ordering::Less;
const KNOWN: bool = (3u8 as i32) < 4 && matches!(FIRST, Ordering::Less);

fn main() {
    use Edition::*;
    println!("{:?}", [A, B, C, D].map(o_enum));
    for (a, b) in [(1, 2), (2, 2), (3, 2), (i32::MIN, i32::MAX), (i32::MAX, i32::MIN), (-1, 0)] {
        println!("{a} {b} {:?}", o_signed(a, b));
        println!("{:?}", o_unsigned(a as u32, b as u32));
        println!("{} {}", o_match(a.into(), b.into()), o_match(b.into(), a.into()));
    }
    println!("{:?} {:?}", o_wide(i128::MIN, 1 << 70), o_wide(1 << 70, 1 << 69));
    println!("{:?} {:?}", o_char('a', '\u{1f600}'), o_char('z', 'z'));
    println!("{:?} {:?} {:?}", o_bool(false, true), o_bool(true, true), o_bool(true, false));
    let mut seen = [Ordering::Equal; 2];
    for (a, b) in [(0, 255), (255, 0), (128, 128)] {
        println!("{} {seen:?}", o_tag(a, b, &mut seen));
    }
    let mut keys = [(2, -1, true), (1, 5, false), (2, -1, false), (1, -5, true), (0, 0, false)]
        .map(|(major, minor, last)| Key { major, minor, last });
    keys.sort();
    println!("{keys:?}");
    keys.sort_by_key(|k| Reverse((k.minor, k.major)));
    println!("{keys:?} {:?} {:?}", keys.iter().max(), keys.iter().min());
    println!("{:?} {:?}", [1, 3, 5, 7].binary_search(&5), [1, 3, 5, 7].binary_search(&4));
    println!("{:?} {:?} {KNOWN}", 1.5f64.partial_cmp(&f64::NAN), A.max(C).clamp(B, D));
}
