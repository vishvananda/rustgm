//! Attribute macros expand in source order. Each receives the item with the
//! attributes still after it, and a later one receives what the earlier one
//! returned; inert attributes stay where they are.
#[probe::stamp(first)]
#[inline]
#[probe::stamp(second)]
fn ordered() -> u8 {
    1 + 2
}

// An emitted attribute macro expands after the one that emitted it.
#[probe::again(inner)]
#[allow(unused)]
const AGAIN: i32 = -1;

#[cfg(rustc_oracle)]
fn main() {
    println!("{}", STAMP_FIRST);
    println!("{}", STAMP_SECOND);
    println!("{}", STAMP_INNER);
    let _ = (ordered(), AGAIN);
}
