use std::{arch::x86_64::*, hint::black_box, mem::transmute};

fn within(actual: f32, expected: f32) {
    let delta = actual - expected;
    assert!(delta < expected * 0.0004 && delta > -expected * 0.0004);
}

fn sse() {
    unsafe {
        let scalar = transmute::<_, __m128>(black_box([0u32, 0x80000000, 0x7fc01234, 0x3f800000]));
        let expected = [0x7f800000, 0x80000000, 0x7fc01234, 0x3f800000];
        assert_eq!(transmute::<_, [u32; 4]>(_mm_rcp_ss(scalar)), expected);
        assert_eq!(transmute::<_, [u32; 4]>(_mm_rsqrt_ss(scalar)), expected);

        let packed = transmute::<_, __m128>(black_box([4.0f32, -0.0, f32::INFINITY, 16.0]));
        let values = transmute::<_, [f32; 4]>(_mm_rcp_ps(packed));
        within(values[0], 0.25);
        assert_eq!(values[1].to_bits(), 0xff800000);
        assert_eq!(values[2].to_bits(), 0);
        within(values[3], 0.0625);

        let values = transmute::<_, [f32; 4]>(_mm_rsqrt_ps(packed));
        within(values[0], 0.5);
        assert_eq!(values[1].to_bits(), 0xff800000);
        assert_eq!(values[2].to_bits(), 0);
        within(values[3], 0.25);
    }
}

#[target_feature(enable = "avx")]
fn avx() {
    unsafe {
        let packed = transmute::<_, __m256>(black_box([
            4.0f32,
            -0.0,
            f32::INFINITY,
            16.0,
            64.0,
            0.0,
            256.0,
            f32::NEG_INFINITY,
        ]));
        let values = transmute::<_, [f32; 8]>(_mm256_rcp_ps(packed));
        within(values[0], 0.25);
        assert_eq!(values[1].to_bits(), 0xff800000);
        assert_eq!(values[2].to_bits(), 0);
        within(values[3], 0.0625);
        within(values[4], 0.015625);
        assert_eq!(values[5].to_bits(), 0x7f800000);
        within(values[6], 0.00390625);
        assert_eq!(values[7].to_bits(), 0x80000000);

        let values = transmute::<_, [f32; 8]>(_mm256_rsqrt_ps(packed));
        within(values[0], 0.5);
        assert_eq!(values[1].to_bits(), 0xff800000);
        assert_eq!(values[2].to_bits(), 0);
        within(values[3], 0.25);
        within(values[4], 0.125);
        assert_eq!(values[5].to_bits(), 0x7f800000);
        within(values[6], 0.0625);
        assert!(values[7].is_nan());
    }
}

fn main() {
    sse();
    unsafe { avx() };
    println!("6 original SSE and AVX reciprocal approximations");
}
