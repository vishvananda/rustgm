// The wrapper's field keeps the slice's length, so the fourth element of a
// three-byte view is out of bounds.
#[repr(transparent)]
struct RawBytes([u8]);

const fn bytes(slice: &[u8]) -> &RawBytes {
    unsafe { &*(slice as *const [u8] as *const RawBytes) }
}

const BYTE: u8 = bytes(&[1, 2, 3]).0[3];

fn main() {
    let _ = BYTE;
}
