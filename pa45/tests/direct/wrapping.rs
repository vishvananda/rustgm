use std::hint::black_box;
fn main() {
    println!("{}", black_box(250u8) + black_box(9));
    println!("{}", black_box(3u8) - black_box(5));
    println!("{}", black_box(200u8) * black_box(2));
    println!("{}", -black_box(i8::MIN));
    println!("{}", black_box(1u32) << black_box(33u32));
    println!("{}", black_box(-8i64) >> black_box(65u32));
    println!("{}", black_box(i128::MAX) * black_box(3));
    println!("{}", [255u8, 2].iter().sum::<u8>());
}
