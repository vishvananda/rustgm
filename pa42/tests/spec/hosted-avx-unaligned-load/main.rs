use std::{
    arch::x86_64::{__m256i, _mm256_lddqu_si256},
    hint::black_box,
    mem::transmute,
};

#[repr(align(64))]
struct Buffer([u8; 96]);

#[target_feature(enable = "avx")]
fn check() {
    let mut buffer = Buffer([0; 96]);
    let mut index = 0;
    while index < 96 {
        buffer.0[index] = (index + 1) as u8;
        index += 1;
    }
    for start in [1usize, 63] {
        let load: [u8; 32] = unsafe {
            let pointer = black_box(buffer.0.as_ptr().add(start).cast::<__m256i>());
            transmute(_mm256_lddqu_si256(pointer))
        };
        let mut lane = 0;
        while lane < 32 {
            assert_eq!(load[lane], (start + lane + 1) as u8);
            lane += 1;
        }
    }
    assert_eq!(buffer.0[0], 1);
    assert_eq!(buffer.0[95], 96);
}

fn main() {
    unsafe { check() };
    println!("AVX unaligned loads preserved all 64 bytes");
}
