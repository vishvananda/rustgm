use std::{arch::x86_64::*, hint::black_box, mem::transmute};

fn bytes(vector: __m128i) -> [u8; 16] {
    unsafe { transmute(vector) }
}

fn vector(bytes: [u8; 16]) -> __m128i {
    unsafe { transmute(black_box(bytes)) }
}

#[target_feature(enable = "sse4.2")]
fn implicit_lengths() {
    let pattern = vector([b'a', b'z', 0, 37, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let text = vector([b'a', b'b', b'z', b'a', 0, 37, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mask = bytes(_mm_cmpistrm::<0>(pattern, text));
    assert_eq!(mask, [13, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let expanded = bytes(_mm_cmpistrm::<0x40>(pattern, text));
    assert_eq!(
        expanded,
        [255, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(_mm_cmpistri::<0>(pattern, text), 0);
    assert_eq!(_mm_cmpistri::<0x40>(pattern, text), 3);
    assert_eq!(
        [
            _mm_cmpistrc::<0>(pattern, text),
            _mm_cmpistro::<0>(pattern, text),
            _mm_cmpistrs::<0>(pattern, text),
            _mm_cmpistrz::<0>(pattern, text),
            _mm_cmpistra::<0>(pattern, text),
        ],
        [1, 1, 1, 1, 0],
    );

    let full = vector([b'b'; 16]);
    assert_eq!(_mm_cmpistri::<0>(pattern, full), 16);
    assert_eq!(_mm_cmpistrc::<0>(pattern, full), 0);
    assert_eq!(_mm_cmpistrz::<0>(pattern, full), 0);
    assert_eq!(_mm_cmpistra::<0>(pattern, full), 1);
}

#[target_feature(enable = "sse4.2")]
fn explicit_lengths() {
    let pattern = vector([b'a', b'z', 0, 37, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let text = vector([b'a', b'b', b'z', b'a', 0, 37, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let pattern_length = black_box(-2);
    let text_length = black_box(-3);
    let mask = bytes(_mm_cmpestrm::<0>(
        pattern,
        pattern_length,
        text,
        text_length,
    ));
    assert_eq!(mask, [5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        _mm_cmpestri::<0>(pattern, pattern_length, text, text_length),
        0
    );
    assert_eq!(
        _mm_cmpestri::<0x40>(pattern, pattern_length, text, text_length),
        2
    );
    assert_eq!(
        [
            _mm_cmpestrc::<0>(pattern, pattern_length, text, text_length),
            _mm_cmpestro::<0>(pattern, pattern_length, text, text_length),
            _mm_cmpestrs::<0>(pattern, pattern_length, text, text_length),
            _mm_cmpestrz::<0>(pattern, pattern_length, text, text_length),
            _mm_cmpestra::<0>(pattern, pattern_length, text, text_length),
        ],
        [1, 1, 1, 1, 0],
    );

    let full = vector([b'b'; 16]);
    assert_eq!(
        _mm_cmpestri::<0>(pattern, pattern_length, full, i32::MIN),
        16
    );
    assert_eq!(
        _mm_cmpestrc::<0>(pattern, pattern_length, full, i32::MIN),
        0
    );
    assert_eq!(
        _mm_cmpestrz::<0>(pattern, pattern_length, full, i32::MIN),
        0
    );
    assert_eq!(
        _mm_cmpestra::<0>(pattern, pattern_length, full, i32::MIN),
        1
    );
}

#[target_feature(enable = "sse4.2")]
fn words() {
    let pattern = vector([0x34, 0x12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let text = vector([
        0x34, 0, 0x34, 0x12, 0x55, 0, 0x34, 0x12, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    assert_eq!(_mm_cmpistri::<1>(pattern, text), 1);
    assert_eq!(_mm_cmpestri::<0x41>(pattern, 1, text, 4), 3);
    let expanded = bytes(_mm_cmpestrm::<0x41>(pattern, 1, text, 4));
    assert_eq!(
        expanded,
        [0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0]
    );
}

fn main() {
    unsafe {
        implicit_lengths();
        explicit_lengths();
        words();
    }
    println!("14 packed string operations preserved lengths, indices, masks and flags");
}
