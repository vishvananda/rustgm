#![feature(f16, f128)]

const HALF_HIGH: f16 = f16::MAX;
const QUAD_LOW: f128 = f128::MIN;

fn require(ok: bool) {
    if !ok {
        let zero = 0u8;
        let _ = 1 / zero;
    }
}

fn main() {
    require(HALF_HIGH == 65504.0_f16);
    require(f16::MIN == -65504.0_f16);
    require(QUAD_LOW == -1.18973149535723176508575932662800702e4932_f128);
    require(f128::MAX == 1.18973149535723176508575932662800702e4932_f128);
}
