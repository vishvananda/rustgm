macro_rules! prefix {
    ($name:ident $text:literal) => { 42u8 };
}

pub fn sample() -> u8 {
    prefix!(ident"word")
}
