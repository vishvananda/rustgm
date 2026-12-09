#![feature(f16, f128, float_minimum_maximum)]

const fn halves(input: u16) -> [u16; 8] {
    let positive = f16::from_bits(input);
    let negative = f16::from_bits(0xc000);
    let n = f16::from_bits(0x7c01);
    let pos_zero = f16::from_bits(0);
    let neg_zero = f16::from_bits(0x8000);
    let small = f16::from_bits(1);
    let normal = f16::from_bits(0x0400);
    let inf = f16::from_bits(0x7c00);
    let propagated = n.minimum(negative).to_bits();
    [
        positive.min(negative).to_bits(),
        positive.max(negative).to_bits(),
        pos_zero.minimum(neg_zero).to_bits(),
        neg_zero.maximum(pos_zero).to_bits(),
        small.minimum(normal).to_bits(),
        n.min(negative).to_bits(),
        (propagated & 0x7fff > 0x7c00) as u16,
        positive.maximum(inf).to_bits(),
    ]
}

const fn quads(input: u128) -> [u128; 8] {
    let positive = f128::from_bits(input);
    let negative = f128::from_bits(0xc000 << 112);
    let n = f128::from_bits((0x7fff << 112) | 1);
    let pos_zero = f128::from_bits(0);
    let neg_zero = f128::from_bits(1 << 127);
    let small = f128::from_bits(1);
    let normal = f128::from_bits(1 << 112);
    let inf = f128::from_bits(0x7fff << 112);
    let propagated = n.maximum(negative).to_bits();
    [
        positive.min(negative).to_bits(),
        positive.max(negative).to_bits(),
        pos_zero.minimum(neg_zero).to_bits(),
        neg_zero.maximum(pos_zero).to_bits(),
        small.minimum(normal).to_bits(),
        n.max(negative).to_bits(),
        (propagated & ((1 << 127) - 1) > (0x7fff << 112)) as u128,
        positive.maximum(inf).to_bits(),
    ]
}

const ONE: [u16; 8] = halves(0x4400);
const TWO: [u128; 8] = quads(0x4001 << 112);

fn main() {
    println!("{ONE:x?}");
    println!("{:x?}", halves(std::hint::black_box(0x4400)));
    println!("{TWO:x?}");
    println!("{:x?}", quads(std::hint::black_box(0x4001 << 112)));
}
