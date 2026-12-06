#![feature(gen_blocks)]

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

static EFFECTS: AtomicU8 = AtomicU8::new(0);

#[inline(never)]
fn observe(value: u8) -> u8 {
    EFFECTS.fetch_add(1, Relaxed);
    value
}

#[inline(never)]
fn advance(value: u8) -> u8 {
    observe(value.wrapping_add(4))
}

fn main() {
    let mut seed = 7u8;
    let mut stream = gen move {
        yield observe(seed);
        yield advance(seed);
    };
    seed = 73;
    assert_eq!(seed, 73);
    assert_eq!(EFFECTS.load(Relaxed), 0);
    assert_eq!(stream.next(), Some(7));
    assert_eq!(EFFECTS.load(Relaxed), 1);
    assert_eq!(Iterator::next(&mut stream), Some(11));
    assert_eq!(EFFECTS.load(Relaxed), 2);
    assert_eq!(stream.next(), None);
    assert_eq!(stream.next(), None);
    assert_eq!(EFFECTS.load(Relaxed), 2);
    println!("73 7 11 None None 2");
}
