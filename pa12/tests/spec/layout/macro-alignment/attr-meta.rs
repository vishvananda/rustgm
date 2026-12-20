macro_rules! apply {
    ($hint:meta) => {
        #[$hint]
        struct Block([u8; 5]);
    };
}
macro_rules! wrap {
    ($size:literal) => {
        apply!(repr(align($size)));
    };
}
wrap!(0x10);
