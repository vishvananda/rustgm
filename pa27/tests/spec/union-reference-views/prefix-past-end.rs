// Three tail elements after the one-byte prefix need four bytes, but the
// slice's allocation has three.
#[repr(C)]
struct Prefixed {
    len: u8,
    tail: [u8],
}

union View<'a> {
    slice: &'a [u8],
    prefixed: &'a Prefixed,
}

const VIEW: &Prefixed = unsafe { View { slice: &[9, 8, 7] }.prefixed };

fn main() {
    let _ = VIEW;
}
