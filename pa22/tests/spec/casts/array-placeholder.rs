fn main() {
    let data = [7u8; 3];
    let ptr = &data as *const [u8; 3] as *const [_; 3] as *const u8;
    let _ = ptr;
}
