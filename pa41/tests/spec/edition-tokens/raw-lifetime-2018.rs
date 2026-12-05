macro_rules! split {
    ($left:lifetime # $right:ident) => { 42u8 };
}

pub fn sample() -> u8 {
    split!('r#name)
}
