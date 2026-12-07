use std::{
    arch::x86_64::{
        __rdtscp, _mm_lfence, _rdrand16_step, _rdrand32_step, _rdrand64_step, _rdseed16_step,
        _rdseed32_step, _rdseed64_step, _rdtsc,
    },
    hint::black_box,
};

macro_rules! check_entropy {
    ($operation:ident, $word:ty) => {{
        let mut success = false;
        for _ in 0..4096 {
            let mut output = <$word>::MAX;
            let status = unsafe { $operation(black_box(&mut output)) };
            assert!(status == 0 || status == 1);
            if status == 1 {
                black_box(output);
                success = true;
                break;
            }
            assert_eq!(output, 0);
        }
        assert!(success);
    }};
}

fn main() {
    check_entropy!(_rdrand16_step, u16);
    check_entropy!(_rdrand32_step, u32);
    check_entropy!(_rdrand64_step, u64);
    check_entropy!(_rdseed16_step, u16);
    check_entropy!(_rdseed32_step, u32);
    check_entropy!(_rdseed64_step, u64);

    let mut auxiliary = u32::MAX;
    let (first, middle, last) = unsafe {
        _mm_lfence();
        let first = _rdtsc();
        _mm_lfence();
        let middle = __rdtscp(black_box(&raw mut auxiliary));
        _mm_lfence();
        let last = _rdtsc();
        (first, middle, last)
    };
    assert!(first != 0 && first <= middle && middle <= last);
    assert_ne!(auxiliary, u32::MAX);
    println!("hardware entropy status and timestamp outputs matched their contracts");
}
