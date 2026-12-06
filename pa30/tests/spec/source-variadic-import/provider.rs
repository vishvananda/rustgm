unsafe extern "C" {
    fn observed_varargs(value: i32, ...) -> i32;
}

pub unsafe fn templated_varargs<T>(value: i32) -> i32 {
    unsafe { observed_varargs(value, 17i32, 2.5f64) }
}
