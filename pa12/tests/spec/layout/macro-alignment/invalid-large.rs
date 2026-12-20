macro_rules! block {
    ($bytes:literal) => {
        #[repr(C, align($bytes))]
        struct Scratch {
            first: u16,
            next: u8,
        }
    };
}
block!(1073741824);
