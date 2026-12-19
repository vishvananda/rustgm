// Slice wrappers view the slice's storage and length, including a shorter
// view of a larger array, a nested wrapper and a wider element.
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

#[repr(transparent)]
struct Wide([u16]);

union Bytes<'a> {
    slice: &'a [u8],
    raw: &'a RawBytes,
    outer: &'a Outer,
}

union Words<'a> {
    slice: &'a [u16],
    wide: &'a Wide,
}

const fn raw(slice: &[u8]) -> &RawBytes {
    unsafe { Bytes { slice }.raw }
}

const fn outer(slice: &[u8]) -> &Outer {
    unsafe { Bytes { slice }.outer }
}

const fn wide(slice: &[u16]) -> &Wide {
    unsafe { Words { slice }.wide }
}

const WHOLE: &RawBytes = raw(&[1, 2, 3]);
const SUM: u8 = match &WHOLE.0 {
    [a, b, c] => *a + *b + *c,
    _ => 0,
};
const TAIL: &RawBytes = match &[4u8, 5, 6] {
    [_, rest @ ..] => raw(rest),
};
const NESTED: &Outer = outer(&[3, 4]);
const PRODUCT: u8 = match &NESTED.inner.bytes {
    [a, b] => *a * *b,
    _ => 0,
};
const WIDE: &Wide = wide(&[300, 400]);

fn main() {
    check(SUM == 6);
    match &TAIL.0 {
        [5, 6] => {}
        _ => check(false),
    }
    check(TAIL.0[1] == 6);
    check(PRODUCT == 12);
    match &WIDE.0 {
        [300, 400] => {}
        _ => check(false),
    }
    let local = raw(&[7, 8]);
    match &local.0 {
        [7, 8] => {}
        _ => check(false),
    }
    check(local.0[1] == 8);
}
