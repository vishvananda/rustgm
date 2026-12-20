macro_rules! block {
    ($bytes:expr_2021) => {
        #[repr(align($bytes))]
        struct Scratch([u32; 5]);
    };
}
block!(64);
