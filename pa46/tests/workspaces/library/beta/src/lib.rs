pub fn total() -> u32 {
    renamed::value() + renamed::extra()
}

pub fn describe() -> String {
    format!("{} {} {}", renamed::NAME, renamed::TEXT.trim(), renamed::mode())
}
