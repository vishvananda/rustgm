fn main() {
    let cell = 7u8;
    let ptr = &cell as *const u8;
    let other: *const u16 = ptr as *const _;
}
