macro_rules! prefixes {
    ($c:literal $raw:literal) => { 42u8 };
}

pub fn sample() -> u8 {
    prefixes!(c"hello" cr#"world"#)
}
