pub fn answer(value: i32) -> i32 {
    value + 2
}

#[unsafe(no_mangle)]
pub static DUAL_OFFSET: i32 = 1;

#[unsafe(no_mangle)]
pub extern "C" fn dual_answer(value: i32) -> i32 {
    answer(value)
}

#[unsafe(export_name = "dual_subtract")]
pub extern "C" fn subtract(left: i32, right: i32) -> i32 {
    left - right
}
