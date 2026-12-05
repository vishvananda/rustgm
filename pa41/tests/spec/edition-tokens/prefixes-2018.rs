macro_rules! prefixes {
    (ident $word:literal c $c:literal cr # $raw:literal #) => { 42u8 };
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    if prefixes!(ident"word" c"hello" cr#"world"#) != 42 {
        unsafe { abort() }
    }
}
