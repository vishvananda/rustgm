type Single = f32;

trait LocalLimit {
    const MAX: u8;
}

impl LocalLimit for Single {
    const MAX: u8 = 37;
}

const HIGH: Single = Single::MAX;
const LOW: f64 = f64::MIN;

fn require(ok: bool) {
    if !ok {
        let zero = 0u8;
        let _ = 1 / zero;
    }
}

fn main() {
    require(HIGH == 3.4028234663852886e38_f32);
    require(f32::MIN == -3.4028234663852886e38_f32);
    require(LOW == -1.7976931348623157e308_f64);
    require(f64::MAX == 1.7976931348623157e308_f64);
    require(<Single as LocalLimit>::MAX == 37);
    match HIGH {
        f32::MAX => (),
        _ => require(false),
    }
}
