// A wrapper with a sized prefix before its slice tail needs the prefix and
// every tail element inside the allocation. Two tail elements after the
// one-byte prefix fit in three bytes.
#[repr(C)]
struct Prefixed {
    len: u8,
    tail: [u8],
}

union View<'a> {
    slice: &'a [u8],
    prefixed: &'a Prefixed,
}

const BACKING: &[u8; 3] = &[9, 8, 7];
const SHORT: &[u8] = match BACKING {
    [init @ .., _] => init,
};
const VIEW: &Prefixed = unsafe { View { slice: SHORT }.prefixed };
const BACK: &[u8] = unsafe { View { prefixed: VIEW }.slice };

fn main() {
    match BACK {
        [9, 8] => {}
        _ => check(false),
    }
}
