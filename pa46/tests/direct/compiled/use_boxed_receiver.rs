fn main() {
    let first = 9u8;
    let second = 54u32;
    let a = boxed_receiver::extract(None, &first as *const u8);
    let b = boxed_receiver::extract(None, &second as *const u32);
    assert_eq!(a, &first as *const u8);
    assert_eq!(b, &second as *const u32);
}
