#![feature(repr_simd, simd_ffi)]

#[repr(simd)]
pub struct Floats([f32; 4]);

#[repr(simd)]
pub struct Doubles([f64; 2]);

#[repr(simd)]
pub struct Integers([i64; 2]);

fn rust_identity(values: Floats) -> Floats {
    values
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_echo_floats(values: Floats) -> Floats {
    values
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_echo_doubles(values: Doubles) -> Doubles {
    values
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_echo_integers(values: Integers) -> Integers {
    values
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_echo_via_rust(values: Floats) -> Floats {
    rust_identity(values)
}

unsafe extern "C" {
    fn rg_observe_simd();
}

fn main() {
    unsafe { rg_observe_simd() }
}
