use std::{
    arch::x86_64::{__m256i, __m512i, _mm256_clmulepi64_epi128, _mm512_clmulepi64_epi128},
    hint::black_box,
    mem::transmute,
};

const A: [u64; 8] = [
    0x8000_0000_0000_0001,
    7,
    0x4000_0000_0000_0003,
    11,
    13,
    0x2000_0000_0000_0005,
    19,
    0x1000_0000_0000_0007,
];
const B: [u64; 8] = [
    23,
    0x0800_0000_0000_0001,
    29,
    0x0400_0000_0000_0003,
    0x0200_0000_0000_0005,
    37,
    0x0100_0000_0000_0007,
    43,
];

fn product(a: u64, mut b: u64) -> u128 {
    let mut shifted = u128::from(a);
    let mut result = 0;
    while b != 0 {
        if b & 1 != 0 {
            result ^= shifted;
        }
        shifted <<= 1;
        b >>= 1;
    }
    result
}

fn verify(words: &[u64], immediate: usize) {
    for (block, pair) in words.chunks_exact(2).enumerate() {
        let base = block * 2;
        let left = A[base + (immediate & 1)];
        let right = B[base + ((immediate >> 4) & 1)];
        assert_eq!(
            u128::from(pair[0]) | (u128::from(pair[1]) << 64),
            product(left, right)
        );
    }
}

#[target_feature(enable = "vpclmulqdq")]
fn verify_ymm() {
    let left = unsafe { transmute::<[u64; 4], __m256i>(black_box([A[0], A[1], A[2], A[3]])) };
    let right = unsafe { transmute::<[u64; 4], __m256i>(black_box([B[0], B[1], B[2], B[3]])) };
    macro_rules! check {
        ($imm:literal) => {
            verify(
                &unsafe {
                    transmute::<__m256i, [u64; 4]>(_mm256_clmulepi64_epi128::<$imm>(left, right))
                },
                $imm,
            )
        };
    }
    check!(0);
    check!(1);
    check!(16);
    check!(17);
    check!(255);
}

#[target_feature(enable = "vpclmulqdq,avx512f")]
fn verify_zmm() {
    let left = unsafe { transmute::<[u64; 8], __m512i>(black_box(A)) };
    let right = unsafe { transmute::<[u64; 8], __m512i>(black_box(B)) };
    macro_rules! check {
        ($imm:literal) => {
            verify(
                &unsafe {
                    transmute::<__m512i, [u64; 8]>(_mm512_clmulepi64_epi128::<$imm>(left, right))
                },
                $imm,
            )
        };
    }
    check!(0);
    check!(1);
    check!(16);
    check!(17);
    check!(255);
}

fn main() {
    assert!(std::is_x86_feature_detected!("vpclmulqdq"));
    unsafe { verify_ymm() };
    if std::is_x86_feature_detected!("avx512f") {
        unsafe { verify_zmm() };
    }
    println!("carryless multiplication preserved each 128-bit lane and its selector");
}
