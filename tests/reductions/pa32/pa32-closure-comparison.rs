#![no_std]

fn check<T, U>(left: &T, right: &U, less: impl Fn(&T, &U) -> bool) -> bool {
    less(left, right)
}

pub fn compare(key: &(u32, u64)) -> bool {
    check(key, &(0u32, 0), |a, b| a < b)
}
