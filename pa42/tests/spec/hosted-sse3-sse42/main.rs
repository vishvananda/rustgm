use std::{
    arch::x86_64::{
        __m128i, _mm_crc32_u8, _mm_crc32_u16, _mm_crc32_u32, _mm_crc32_u64, _mm_lddqu_si128,
    },
    hint::black_box,
    mem::transmute,
};

#[repr(align(64))]
struct Aligned([u8; 80]);

#[target_feature(enable = "sse3")]
fn unaligned_load() {
    let mut source = Aligned(black_box([0u8; 80]));
    let expected = black_box([
        83u8, 8, 135, 48, 73, 213, 61, 70, 11, 26, 244, 98, 109, 126, 13, 47,
    ]);
    source.0[57..73].copy_from_slice(&expected);
    let actual = unsafe {
        let address = source.0.as_ptr().add(57).cast::<__m128i>();
        transmute::<__m128i, [u8; 16]>(_mm_lddqu_si128(black_box(address)))
    };
    assert_eq!(actual, expected);
}

#[target_feature(enable = "sse4.2")]
fn crc32() {
    let seed = black_box(0x5c8e_73a9);
    assert_eq!(_mm_crc32_u8(seed, black_box(0xd1)), 0xfb1d_82b1);
    assert_eq!(_mm_crc32_u16(seed, black_box(0xf280)), 0x81a0_5c38);
    assert_eq!(_mm_crc32_u32(seed, black_box(0xa637_5e12)), 0xb7ba_811b);

    let wide = black_box(0xfdb9_7531_5c8e_73a9);
    let input = black_box(0xe478_1d0a_835b_ae6c);
    let result = _mm_crc32_u64(wide, input);
    assert_eq!(result, 0xdec1_0391);
    assert_eq!(result, _mm_crc32_u64(u64::from(seed), input));
}

fn main() {
    unsafe {
        unaligned_load();
        crc32();
    }
    println!("SSE3 unaligned load and four CRC32C widths passed");
}
