// Two `u16` elements fit in the four bytes, but a byte array does not
// give them their alignment.
#[repr(transparent)]
struct Wide([u16]);

union View<'a> {
    slice: &'a [u8],
    wide: &'a Wide,
}

const BACKING: &[u8; 4] = &[1, 2, 3, 4];
const SHORT: &[u8] = match BACKING {
    [init @ .., _, _] => init,
};
const WIDE: &Wide = unsafe { View { slice: SHORT }.wide };

fn main() {
    let _ = WIDE;
}
