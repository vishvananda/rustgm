#[repr(C)]
pub struct Pair {
    pub real: f64,
    pub word: u64,
}

unsafe extern "sysv64" {
    fn foreign_pair(value: Pair) -> Pair;
    fn foreign_variadic(tag: i32, ...) -> i32;
}

unsafe extern "sysv64-unwind" {
    fn foreign_unwinding(tag: i32) -> i32;
}

pub fn direct<T>(value: Pair) -> Pair {
    unsafe { foreign_pair(value) }
}

pub fn pointer<T>() -> unsafe extern "sysv64" fn(Pair) -> Pair {
    foreign_pair
}

pub fn var_direct<T>(tag: i32) -> i32 {
    unsafe { foreign_variadic(tag, 17i32, 2.5f64) }
}

pub fn var_pointer<T>() -> unsafe extern "sysv64" fn(i32, ...) -> i32 {
    foreign_variadic
}

pub fn unwind_pointer<T>() -> unsafe extern "sysv64-unwind" fn(i32) -> i32 {
    foreign_unwinding
}
