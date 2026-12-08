use std::arch::x86_64::*;
use std::mem::transmute;

fn show<const N: usize>(bytes: [u8; N]) {
    for byte in bytes {
        print!("{byte:02x}");
    }
    println!();
}

fn operands<const N: usize>() -> ([u8; N], [u8; N], [u8; N]) {
    let mut inputs = [0u8; N];
    let mut factors = [0u8; N];
    let mut rows = [0u8; N];
    for index in 0..N {
        inputs[index] = (index as u8).wrapping_mul(29);
        factors[index] = (index as u8).wrapping_mul(17).wrapping_add(0x87);
        rows[index] = (0x80u8 >> (index % 8)).rotate_right((index / 8) as u32);
    }
    (inputs, factors, rows)
}

#[target_feature(enable = "gfni")]
fn lanes_128() {
    let (input, factors, rows) = operands::<16>();
    let input: __m128i = unsafe { transmute(input) };
    let factors: __m128i = unsafe { transmute(factors) };
    let rows: __m128i = unsafe { transmute(rows) };
    unsafe {
        show::<16>(transmute(_mm_gf2p8mul_epi8(input, factors)));
        show::<16>(transmute(_mm_gf2p8affine_epi64_epi8::<0xa5>(input, rows)));
        show::<16>(transmute(_mm_gf2p8affineinv_epi64_epi8::<0x5a>(
            input, rows,
        )));
    }
}

#[target_feature(enable = "gfni,avx")]
fn lanes_256() {
    let (input, factors, rows) = operands::<32>();
    let input: __m256i = unsafe { transmute(input) };
    let factors: __m256i = unsafe { transmute(factors) };
    let rows: __m256i = unsafe { transmute(rows) };
    unsafe {
        show::<32>(transmute(_mm256_gf2p8mul_epi8(input, factors)));
        show::<32>(transmute(_mm256_gf2p8affine_epi64_epi8::<0xa5>(
            input, rows,
        )));
        show::<32>(transmute(_mm256_gf2p8affineinv_epi64_epi8::<0x5a>(
            input, rows,
        )));
    }
}

fn main() {
    unsafe {
        lanes_128();
        lanes_256();
    }
}
