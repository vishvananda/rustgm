use std::arch::x86_64::*;
use std::mem::transmute;

#[target_feature(enable = "f16c")]
unsafe fn directed() {
    unsafe {
        let four = transmute([0x3f801000u32, 0xbf801000, 0, 0x80000000]);
        let eight = transmute([
            0x3f801000u32,
            0xbf801000,
            0,
            0x80000000,
            0x40000000,
            0xc0000000,
            0x3f800000,
            0x3f000000,
        ]);
        let up: [u16; 8] = transmute(_mm_cvtps_ph::<2>(four));
        let down: [u16; 8] = transmute(_mm256_cvtps_ph::<1>(eight));
        assert_eq!(up, [0x3c01, 0xbc00, 0, 0x8000, 0, 0, 0, 0]);
        assert_eq!(
            down,
            [0x3c00, 0xbc01, 0, 0x8000, 0x4000, 0xc000, 0x3c00, 0x3800]
        );
    }
}

fn main() {
    unsafe { directed() };
    println!("F16C narrows with directed rounding and clears its unused lanes");
}
