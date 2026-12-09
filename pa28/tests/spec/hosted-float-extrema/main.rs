#![feature(float_minimum_maximum)]

const fn f32_cases(value: f32) -> [u32; 8] {
    let signal = f32::from_bits(0x7f80_0042);
    [
        value.min(signal).to_bits(),
        signal.max(-value).to_bits(),
        0.0_f32.minimum(-0.0).to_bits(),
        (-0.0_f32).maximum(0.0).to_bits(),
        signal.minimum(value).is_nan() as u32,
        value.maximum(signal).is_nan() as u32,
        f32::from_bits(1).minimum(value).to_bits(),
        (-value).maximum(f32::NEG_INFINITY).to_bits(),
    ]
}

const fn f64_cases(value: f64) -> [u64; 8] {
    let signal = f64::from_bits(0x7ff0_0000_0000_0042);
    [
        value.min(signal).to_bits(),
        signal.max(-value).to_bits(),
        0.0_f64.minimum(-0.0).to_bits(),
        (-0.0_f64).maximum(0.0).to_bits(),
        signal.minimum(value).is_nan() as u64,
        value.maximum(signal).is_nan() as u64,
        f64::from_bits(1).minimum(value).to_bits(),
        (-value).maximum(f64::NEG_INFINITY).to_bits(),
    ]
}

const F32: [u32; 8] = f32_cases(4.5);
const F64: [u64; 8] = f64_cases(9.25);

fn main() {
    let r32 = f32_cases(std::hint::black_box(4.5));
    let r64 = f64_cases(std::hint::black_box(9.25));
    for [a, b, c, d, e, f, g, h] in [F32, r32] {
        println!("{a:x} {b:x} {c:x} {d:x} {e} {f} {g:x} {h:x}");
    }
    for [a, b, c, d, e, f, g, h] in [F64, r64] {
        println!("{a:x} {b:x} {c:x} {d:x} {e} {f} {g:x} {h:x}");
    }
}
