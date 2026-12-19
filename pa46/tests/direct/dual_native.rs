unsafe extern "C" {
    static DUAL_OFFSET: i32;
    fn dual_answer(value: i32) -> i32;
    fn dual_subtract(left: i32, right: i32) -> i32;
}

fn main() {
    // SAFETY: The linked library defines this i32 and both functions with these C signatures.
    let answer = unsafe { dual_subtract(dual_answer(40), DUAL_OFFSET) };
    println!("{answer}");
}
