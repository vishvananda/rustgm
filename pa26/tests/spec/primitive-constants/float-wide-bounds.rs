#![feature(f16, f128)]

const HALF_HIGH: f16 = f16::MAX * 1.0;
const QUAD_LOW: f128 = f128::MIN * 1.0;

fn half() -> (f16, f16) {
    (HALF_HIGH, f16::MIN)
}

fn quad() -> (f128, f128) {
    (QUAD_LOW, f128::MAX)
}

fn main() {
    let _ = half();
    let _ = quad();
}
