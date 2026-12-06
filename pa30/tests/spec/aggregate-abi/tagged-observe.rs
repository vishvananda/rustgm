#[repr(C)]
pub enum FloatValue {
    Empty,
    Real(f64),
}

#[repr(C)]
pub enum MixedValue {
    Real(f64),
    Integer(u64),
}

#[repr(C, u8)]
pub enum SmallValue {
    Empty,
    Real(f32),
}

unsafe extern "C" {
    safe fn host_float(value: FloatValue) -> FloatValue;
    safe fn host_mixed(value: MixedValue) -> MixedValue;
    safe fn host_small(value: SmallValue) -> SmallValue;
    safe fn print_imports(floating: f64, mixed: u64, small: f32);
    safe fn check_exports();
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_float(value: FloatValue) -> FloatValue {
    match value {
        FloatValue::Empty => FloatValue::Real(1.25),
        FloatValue::Real(value) => FloatValue::Real(value + 2.0),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_mixed_value(value: MixedValue) -> MixedValue {
    match value {
        MixedValue::Real(value) => MixedValue::Real(value),
        MixedValue::Integer(value) => MixedValue::Integer(value + 7),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_small(value: SmallValue) -> SmallValue {
    value
}

fn main() {
    let floating = match host_float(FloatValue::Real(2.25)) {
        FloatValue::Real(value) => value,
        FloatValue::Empty => 0.0,
    };
    let mixed = match host_mixed(MixedValue::Integer(37)) {
        MixedValue::Integer(value) => value,
        MixedValue::Real(_) => 0,
    };
    let small = match host_small(SmallValue::Real(1.25)) {
        SmallValue::Real(value) => value,
        SmallValue::Empty => 0.0,
    };
    print_imports(floating, mixed, small);
    check_exports();
}
