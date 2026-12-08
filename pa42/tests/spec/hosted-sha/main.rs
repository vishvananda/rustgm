use std::arch::x86_64::*;
use std::mem::transmute;

fn display(value: __m128i) {
    let words: [u32; 4] = unsafe { transmute(value) };
    for word in words {
        print!("{word:08x}");
    }
    println!();
}

#[target_feature(enable = "sha")]
fn compare() {
    let a = unsafe { transmute([0x8bad_f00d_u32, 0x7654_3210, 0x0123_4567, 0xa5a5_5a5a]) };
    let b = unsafe { transmute([0x9e37_79b9_u32, 0xa1b2_c3d4, 0x6c8e_9cf5, 0xfedc_ba98]) };
    let k = unsafe { transmute([0xb5c0_fbcf_u32, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1]) };
    display(_mm_sha1msg1_epu32(a, b));
    display(_mm_sha1msg2_epu32(a, b));
    display(_mm_sha1nexte_epu32(a, b));
    display(_mm_sha1rnds4_epu32::<0>(a, b));
    display(_mm_sha1rnds4_epu32::<1>(a, b));
    display(_mm_sha1rnds4_epu32::<2>(a, b));
    display(_mm_sha1rnds4_epu32::<3>(a, b));
    display(_mm_sha256msg1_epu32(a, b));
    display(_mm_sha256msg2_epu32(a, b));
    display(_mm_sha256rnds2_epu32(a, b, k));
}

fn main() {
    unsafe { compare() };
}
