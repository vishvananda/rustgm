macro_rules! block {
    ($bytes:expr) => {
        #[repr(align($bytes))]
        struct Scratch([u32; 5]);
    };
}
block!(4 * 16);
