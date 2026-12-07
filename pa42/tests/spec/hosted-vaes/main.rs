use std::{
    arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_aesdec_si128, _mm_aesdeclast_si128, _mm_aesenc_si128,
        _mm_aesenclast_si128, _mm256_aesdec_epi128, _mm256_aesdeclast_epi128, _mm256_aesenc_epi128,
        _mm256_aesenclast_epi128, _mm512_aesdec_epi128, _mm512_aesdeclast_epi128,
        _mm512_aesenc_epi128, _mm512_aesenclast_epi128,
    },
    hint::black_box,
    mem::transmute,
};

const STATE: [u64; 8] = [
    0x0807_0605_0403_0201,
    0x9080_7060_5040_3020,
    0x1928_3746_5544_3322,
    0x3564_19a4_b4c0_d3a1,
    0x7a18_d9a5_b6b8_c2c1,
    0x6d9c_da3e_b354_20fe,
    0xaabb_cc01_92dd_fe15,
    0x5a4b_8091_4f2f_ac9e,
];
const KEY: [u64; 8] = [
    0x1020_3040_5060_7080,
    0x1122_3344_5566_7788,
    0x9a6b_5c4d_3e2f_1011,
    0x82ba_871d_377e_60c4,
    0x048e_88fd_5b8d_76f1,
    0x13a0_61f3_89bd_0211,
    0x51a3_b7c2_fe17_0189,
    0x9d12_23b3_46c6_77e7,
];

macro_rules! check_round {
    ($words:literal, $vector:ty, $state:expr, $key:expr, $wide:ident, $legacy:ident) => {{
        let state = black_box($state);
        let key = black_box($key);
        let result = unsafe {
            let state = transmute::<[u64; $words], $vector>(state);
            let key = transmute::<[u64; $words], $vector>(key);
            transmute::<$vector, [u64; $words]>($wide(state, key))
        };
        let mut expected = [0u64; $words];
        let mut lane = 0;
        while lane < $words {
            let [a, b] = unsafe {
                let state = transmute::<[u64; 2], __m128i>([state[lane], state[lane + 1]]);
                let key = transmute::<[u64; 2], __m128i>([key[lane], key[lane + 1]]);
                transmute::<__m128i, [u64; 2]>($legacy(state, key))
            };
            expected[lane] = a;
            expected[lane + 1] = b;
            lane += 2;
        }
        assert_eq!(result, expected);
    }};
}

#[target_feature(enable = "vaes,aes")]
fn verify_ymm() {
    let state = [STATE[0], STATE[1], STATE[2], STATE[3]];
    let key = [KEY[0], KEY[1], KEY[2], KEY[3]];
    check_round!(
        4,
        __m256i,
        state,
        key,
        _mm256_aesenc_epi128,
        _mm_aesenc_si128
    );
    check_round!(
        4,
        __m256i,
        state,
        key,
        _mm256_aesenclast_epi128,
        _mm_aesenclast_si128
    );
    check_round!(
        4,
        __m256i,
        state,
        key,
        _mm256_aesdec_epi128,
        _mm_aesdec_si128
    );
    check_round!(
        4,
        __m256i,
        state,
        key,
        _mm256_aesdeclast_epi128,
        _mm_aesdeclast_si128
    );
}

#[target_feature(enable = "vaes,aes,avx512f")]
fn verify_zmm() {
    check_round!(
        8,
        __m512i,
        STATE,
        KEY,
        _mm512_aesenc_epi128,
        _mm_aesenc_si128
    );
    check_round!(
        8,
        __m512i,
        STATE,
        KEY,
        _mm512_aesenclast_epi128,
        _mm_aesenclast_si128
    );
    check_round!(
        8,
        __m512i,
        STATE,
        KEY,
        _mm512_aesdec_epi128,
        _mm_aesdec_si128
    );
    check_round!(
        8,
        __m512i,
        STATE,
        KEY,
        _mm512_aesdeclast_epi128,
        _mm_aesdeclast_si128
    );
}

fn main() {
    assert!(std::is_x86_feature_detected!("vaes"));
    assert!(std::is_x86_feature_detected!("aes"));
    unsafe { verify_ymm() };
    if std::is_x86_feature_detected!("avx512f") {
        unsafe { verify_zmm() };
    }
    println!("wide AES rounds matched the 128-bit AES rounds in every lane");
}
