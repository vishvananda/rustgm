use std::arch::x86_64::{
    __m128i, _mm_aesdec_si128, _mm_aesdeclast_si128, _mm_aesenc_si128, _mm_aesenclast_si128,
    _mm_aesimc_si128, _mm_aeskeygenassist_si128, _mm_clmulepi64_si128,
};

fn print_block(value: __m128i) {
    let bits = unsafe { std::mem::transmute::<__m128i, u128>(value) };
    println!("{bits:032x}");
}

#[target_feature(enable = "aes,pclmulqdq")]
#[inline(never)]
fn check(state: __m128i, key: __m128i) {
    print_block(_mm_aesenc_si128(state, key));
    print_block(_mm_aesenclast_si128(state, key));
    print_block(_mm_aesdec_si128(state, key));
    print_block(_mm_aesdeclast_si128(state, key));
    print_block(_mm_aesimc_si128(state));
    print_block(_mm_aeskeygenassist_si128::<0x1b>(state));
    print_block(_mm_clmulepi64_si128::<0x00>(state, key));
    print_block(_mm_clmulepi64_si128::<0x01>(state, key));
    print_block(_mm_clmulepi64_si128::<0x10>(state, key));
    print_block(_mm_clmulepi64_si128::<0x11>(state, key));
    print_block(_mm_clmulepi64_si128::<0xff>(state, key));
}

fn main() {
    unsafe {
        let state = std::mem::transmute::<u128, __m128i>(0x0f0e_0d0c_0b0a_0908_0706_0504_0302_0100);
        let key = std::mem::transmute::<u128, __m128i>(0x1f1e_1d1c_1b1a_1918_1716_1514_1312_1110);
        check(state, key);
    }
}
