use std::arch::x86_64::*;
use std::mem::transmute;

#[target_feature(enable = "sse2")]
fn sse() -> [f32; 4] {
    let a = _mm_set_ps(4.0, 3.0, 2.0, 1.0);
    let b = _mm_set_ps(40.0, 30.0, 20.0, 10.0);
    let sum = _mm_add_ps(a, b);
    let result = _mm_shuffle_ps::<0x1b>(sum, sum);
    unsafe { std::mem::transmute::<__m128, [f32; 4]>(result) }
}

#[target_feature(enable = "avx2")]
fn avx2() -> [i32; 8] {
    let a = _mm256_set_epi32(8, 7, 6, 5, 4, 3, 2, 1);
    let b = _mm256_set_epi32(80, 70, 60, 50, 40, 30, 20, 10);
    let sum = _mm256_add_epi32(a, b);
    let result = _mm256_slli_epi32::<3>(sum);
    unsafe { std::mem::transmute::<__m256i, [i32; 8]>(result) }
}

#[target_feature(enable = "avx2")]
fn gather() -> [i32; 8] {
    let values = [70, 71, 72, 73, 74, 75, 76, 77];
    let source = _mm256_set_epi32(7, 6, 5, 4, 3, 2, 1, 0);
    let offsets = _mm256_set_epi32(i32::MIN, 0, 4, i32::MAX, -2, -1, i32::MAX, -3);
    let mask = _mm256_set_epi32(0, -1, i32::MIN, 5, -1, i32::MIN, 1, -1);
    let result =
        unsafe { _mm256_mask_i32gather_epi32::<4>(source, values.as_ptr().add(3), offsets, mask) };
    unsafe { std::mem::transmute::<__m256i, [i32; 8]>(result) }
}

macro_rules! check_lanes {
    ($result:expr, $lane:ty, $expected:expr) => {
        assert_eq!(transmute::<_, $lane>($result), $expected);
    };
}

#[target_feature(enable = "avx2")]
fn integer_gathers() {
    let dwords = std::hint::black_box([10i32, 11, 12, 13, 14, 15, 16, 17]);
    let qwords = std::hint::black_box([20i64, 21, 22, 23, 24, 25, 26, 27]);
    unsafe {
        let dwords = dwords.as_ptr().add(3);
        let qwords = qwords.as_ptr().add(3);
        let dword_offsets = transmute([-2i32, i32::MIN, 0, 2]);
        let qword_offsets = transmute([-2i64, i64::MAX]);
        let wide_qword_offsets = transmute([-2i64, i64::MAX, 0, 2]);
        let source_dwords = transmute([91i32, 92, 93, 94]);
        let source_qwords = transmute([91i64, 92]);
        let wide_source_qwords = transmute([91i64, 92, 93, 94]);
        let mask_dwords = transmute([i32::MIN, 1, -1, 0]);
        let mask_qwords = transmute([i64::MIN, 1]);
        let wide_mask_qwords = transmute([i64::MIN, 1, -1, 0]);
        check_lanes!(
            _mm_mask_i32gather_epi32::<4>(source_dwords, dwords, dword_offsets, mask_dwords),
            [i32; 4],
            [11, 92, 13, 94]
        );
        check_lanes!(
            _mm_mask_i64gather_epi32::<4>(source_dwords, dwords, qword_offsets, mask_dwords),
            [i32; 4],
            [11, 92, 0, 0]
        );
        check_lanes!(
            _mm256_mask_i64gather_epi32::<4>(
                source_dwords,
                dwords,
                wide_qword_offsets,
                mask_dwords
            ),
            [i32; 4],
            [11, 92, 13, 94]
        );
        check_lanes!(
            _mm_mask_i32gather_epi64::<8>(source_qwords, qwords, dword_offsets, mask_qwords),
            [i64; 2],
            [21, 92]
        );
        check_lanes!(
            _mm256_mask_i32gather_epi64::<8>(
                wide_source_qwords,
                qwords,
                dword_offsets,
                wide_mask_qwords
            ),
            [i64; 4],
            [21, 92, 23, 94]
        );
        check_lanes!(
            _mm_mask_i64gather_epi64::<8>(source_qwords, qwords, qword_offsets, mask_qwords),
            [i64; 2],
            [21, 92]
        );
        check_lanes!(
            _mm256_mask_i64gather_epi64::<8>(
                wide_source_qwords,
                qwords,
                wide_qword_offsets,
                wide_mask_qwords
            ),
            [i64; 4],
            [21, 92, 23, 94]
        );
    }
}

#[target_feature(enable = "avx2")]
fn floating_gathers() {
    let single_values = std::hint::black_box([
        0u32, 0x7fc12345, 0, 0x80000000, 0, 0x7f800000, 0, 0xff800000,
    ]);
    let double_values =
        std::hint::black_box([0u64, 0x7ff8000000001234, 0, 0x8000000000000000, 0, 0, 0, 0]);
    unsafe {
        let singles = single_values.as_ptr().add(3).cast::<f32>();
        let doubles = double_values.as_ptr().add(3).cast::<f64>();
        let dword_offsets = transmute([-2i32, i32::MIN, 0, 2]);
        let wide_dword_offsets = transmute([-2i32, i32::MIN, 0, 2, 4, i32::MAX, 2, i32::MIN]);
        let qword_offsets = transmute([-2i64, i64::MAX]);
        let wide_qword_offsets = transmute([-2i64, i64::MAX, 0, 2]);
        let source_singles = transmute([91u32, 0xffc0abcd, 93, 1]);
        let wide_source_singles = transmute([91u32, 0xffc0abcd, 93, 1, 95, 96, 97, 98]);
        let source_doubles = transmute([91u64, 0xfff800000000abcd]);
        let wide_source_doubles = transmute([91u64, 0xfff800000000abcd, 93, 1]);
        let mask_singles = transmute([-0.0f32, 1.0, -0.0, 0.0]);
        let wide_mask_singles = transmute([-0.0f32, 1.0, -0.0, 0.0, -0.0, 1.0, -0.0, 0.0]);
        let mask_doubles = transmute([-0.0f64, 1.0]);
        let wide_mask_doubles = transmute([-0.0f64, 1.0, -0.0, 0.0]);
        let expected_singles = [0x7fc12345, 0xffc0abcd, 0x80000000, 1];
        let expected_doubles = [
            0x7ff8000000001234,
            0xfff800000000abcd,
            0x8000000000000000,
            1,
        ];
        check_lanes!(
            _mm_mask_i32gather_ps::<4>(source_singles, singles, dword_offsets, mask_singles),
            [u32; 4],
            expected_singles
        );
        check_lanes!(
            _mm256_mask_i32gather_ps::<4>(
                wide_source_singles,
                singles,
                wide_dword_offsets,
                wide_mask_singles
            ),
            [u32; 8],
            [
                0x7fc12345, 0xffc0abcd, 0x80000000, 1, 0xff800000, 96, 0x7f800000, 98
            ]
        );
        check_lanes!(
            _mm_mask_i64gather_ps::<4>(source_singles, singles, qword_offsets, mask_singles),
            [u32; 4],
            [0x7fc12345, 0xffc0abcd, 0, 0]
        );
        check_lanes!(
            _mm256_mask_i64gather_ps::<4>(
                source_singles,
                singles,
                wide_qword_offsets,
                mask_singles
            ),
            [u32; 4],
            expected_singles
        );
        check_lanes!(
            _mm_mask_i32gather_pd::<8>(source_doubles, doubles, dword_offsets, mask_doubles),
            [u64; 2],
            [0x7ff8000000001234, 0xfff800000000abcd]
        );
        check_lanes!(
            _mm256_mask_i32gather_pd::<8>(
                wide_source_doubles,
                doubles,
                dword_offsets,
                wide_mask_doubles
            ),
            [u64; 4],
            expected_doubles
        );
        check_lanes!(
            _mm_mask_i64gather_pd::<8>(source_doubles, doubles, qword_offsets, mask_doubles),
            [u64; 2],
            [0x7ff8000000001234, 0xfff800000000abcd]
        );
        check_lanes!(
            _mm256_mask_i64gather_pd::<8>(
                wide_source_doubles,
                doubles,
                wide_qword_offsets,
                wide_mask_doubles
            ),
            [u64; 4],
            expected_doubles
        );
    }
}

fn main() {
    let [a, b, c, d] = unsafe { sse() };
    println!("{a} {b} {c} {d}");
    let [a, b, c, d, e, f, g, h] = unsafe { avx2() };
    println!("{a} {b} {c} {d} {e} {f} {g} {h}");
    let [a, b, c, d, e, f, g, h] = unsafe { gather() };
    println!("{a} {b} {c} {d} {e} {f} {g} {h}");
    unsafe { integer_gathers() };
    unsafe { floating_gathers() };
    println!("16 AVX2 gather forms");
}
