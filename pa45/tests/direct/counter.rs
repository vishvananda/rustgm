pub fn bump<T: Copy + Into<u64>>(base: u8, _unused: T) -> u8 {
    base + std::hint::black_box(10)
}
