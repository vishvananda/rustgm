macro_rules! field {
    ($bytes:literal) => {
        #[repr(C, packed($bytes))]
        struct Field {
            first: u8,
            next: u64,
        }
    };
}
macro_rules! wrap {
    ($size:literal) => {
        field!($size);
    };
}
wrap!(3);
