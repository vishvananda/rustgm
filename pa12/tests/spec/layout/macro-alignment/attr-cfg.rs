macro_rules! choose {
    ($size:literal) => {
        #[cfg_attr(all(), repr(align($size)))]
        struct Marker;
    };
}
choose!(128);
