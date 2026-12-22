// The inlining attributes are facts of a function's LowIR, for the
// backend's inliner and block placement: `#[inline]` a hint,
// `#[inline(always)]` a demand, `#[inline(never)]` a refusal, `#[cold]`
// the function's temperature. A generic function's instances and a
// method carry their definition's.

#[inline]
fn hinted(x: u32) -> u32 {
    x + 1
}

#[inline(always)]
fn always(x: u32) -> u32 {
    x + 2
}

#[inline(never)]
fn never(x: u32) -> u32 {
    x + 3
}

#[cold]
fn cold(x: u32) -> u32 {
    x + 4
}

#[cold]
#[inline(never)]
fn both(x: u32) -> u32 {
    x + 5
}

#[inline]
fn generic<T: Copy>(x: T) -> T {
    x
}

struct Counter;

impl Counter {
    #[inline]
    fn method(&self, x: u32) -> u32 {
        x + 6
    }
}

fn plain(x: u32) -> u32 {
    x + 7
}

// Aborts unless `ok`: an index out of the array's bounds.
fn check(ok: bool) -> u8 {
    let slots = [7u8; 1];
    slots[if ok { 0 } else { 1 }]
}

fn main() {
    let sum = hinted(1)
        + always(1)
        + never(1)
        + cold(1)
        + both(1)
        + generic(1u32)
        + generic(1u8) as u32
        + Counter.method(1)
        + plain(1);
    check(sum == 37);
}
