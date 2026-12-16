const BYTE: i8 = rotate_right(-127i8, 9);
const WIDE: u128 = rotate_left(3u128, 255);

#[unsafe(no_mangle)]
pub extern "C" fn constant_byte() -> i8 {
    BYTE
}
#[unsafe(no_mangle)]
pub extern "C" fn constant_wide() -> u128 {
    WIDE
}
#[unsafe(no_mangle)]
pub extern "C" fn byte(x: i8, n: u32) -> i8 {
    rotate_right(x, n)
}
#[unsafe(no_mangle)]
pub extern "C" fn wide(n: u32) -> u128 {
    rotate_left(3u128, n)
}
