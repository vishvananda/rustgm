use std::hint::black_box;

macro_rules! matrix {
    ($ty:ty) => {{
        const BITS: u32 = <$ty>::BITS;
        const HIGH: $ty = 1 << (BITS - 1);
        const INPUT: $ty = HIGH | 5;
        const METRICS: (u32, u32, u32, $ty, $ty, $ty, $ty) = (
            INPUT.count_ones(),
            INPUT.leading_zeros(),
            INPUT.trailing_zeros(),
            INPUT.reverse_bits(),
            INPUT.swap_bytes(),
            INPUT.rotate_left(1),
            INPUT.rotate_right(BITS + 1),
        );
        let value = black_box(INPUT);
        let zero = black_box(0 as $ty);
        assert_eq!(
            (value.count_ones(), value.leading_zeros(), value.trailing_zeros(),
             value.reverse_bits(), value.swap_bytes(), value.rotate_left(black_box(1)),
             value.rotate_right(black_box(BITS + 1))),
            METRICS,
        );
        let swapped = ((5 as $ty) << (BITS - 8)) | (128 as $ty);
        assert_eq!(METRICS, (3, 0, 0, HIGH | (HIGH >> 2) | 1, swapped, 11, HIGH | (HIGH >> 1) | 2));
        assert_eq!((zero.leading_zeros(), zero.trailing_zeros(), zero.count_ones()), (BITS, BITS, 0));
    }};
}

fn main() {
    matrix!(u8);
    matrix!(u16);
    matrix!(u32);
    matrix!(u64);
    matrix!(u128);
    matrix!(usize);
    let signed = black_box(i128::MIN | 5);
    assert_eq!(signed.count_ones(), 3);
    assert_eq!(signed.reverse_bits() as u128, (5u128 << 125) | 1);
    println!("selected bit counts and permutations match");
}
