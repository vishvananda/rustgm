// A pointer cast views a `str` or slice through a transparent wrapper of
// it. The wrapper's field is the original storage with its length.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

#[repr(transparent)]
struct Raw {
    text: str,
}

#[repr(transparent)]
struct RawBytes([u8]);

#[repr(transparent)]
struct Inner {
    bytes: [u8],
}

#[repr(transparent)]
struct Outer {
    inner: Inner,
}

const fn raw(text: &str) -> &Raw {
    unsafe { &*(text as *const str as *const Raw) }
}

const fn bytes(slice: &[u8]) -> &RawBytes {
    unsafe { &*(slice as *const [u8] as *const RawBytes) }
}

const fn outer(slice: &[u8]) -> &Outer {
    unsafe { &*(slice as *const [u8] as *const Outer) }
}

const fn text_bytes(text: &str) -> &[u8] {
    unsafe { &*(text as *const str as *const [u8]) }
}

const NULL: &Raw = raw("null");
const TEXT: bool = match text_bytes(&NULL.text) {
    [b'n', b'u', b'l', b'l'] => true,
    _ => false,
};
const SUM: u8 = match &bytes(&[1, 2, 3]).0 {
    [a, b, c] => *a + *b + *c,
    _ => 0,
};
const PRODUCT: u8 = match &outer(&[3, 4]).inner.bytes {
    [a, b] => *a * *b,
    _ => 0,
};

fn main() {
    check(TEXT);
    check(SUM == 6);
    check(PRODUCT == 12);
    match text_bytes(&raw("ab").text) {
        [b'a', b'b'] => {}
        _ => check(false),
    }
}
