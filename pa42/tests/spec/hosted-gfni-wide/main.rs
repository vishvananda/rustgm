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

#[target_feature(enable = "gfni,avx512f")]
fn lanes_512() {
    let (input, factors, rows) = operands::<64>();
    let input: __m512i = unsafe { transmute(input) };
    let factors: __m512i = unsafe { transmute(factors) };
    let rows: __m512i = unsafe { transmute(rows) };
    unsafe {
        show::<64>(transmute(_mm512_gf2p8mul_epi8(input, factors)));
        show::<64>(transmute(_mm512_gf2p8affine_epi64_epi8::<0xa5>(
            input, rows,
        )));
        show::<64>(transmute(_mm512_gf2p8affineinv_epi64_epi8::<0x5a>(
            input, rows,
        )));
    }
}

fn main() {
    unsafe {
        lanes_512();
    }
}
