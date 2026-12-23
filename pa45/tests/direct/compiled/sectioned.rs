unsafe extern "C" {
    fn missing_when_unused() -> i32;
}

pub fn live(n: i32) -> i32 {
    n * 3
}

pub fn unused() -> i32 {
    // SAFETY: This declaration would need a definition before use.
    // No caller in this program reaches the function.
    unsafe { missing_when_unused() }
}
