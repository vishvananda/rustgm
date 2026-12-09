extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn use_pair(value: base::Pair) -> base::Pair {
    let echo: extern "sysv64" fn(base::Pair) -> base::Pair = base::echo_pair;
    echo(value)
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn use_unwind(code: i32) -> i32 {
    let relay: unsafe extern "sysv64-unwind" fn(i32) -> i32 = base::relay_unwind;
    unsafe { relay(code) }
}

#[cfg(wrong_c)]
pub fn wrong_c() -> extern "C" fn(base::Pair) -> base::Pair {
    base::echo_pair
}

#[cfg(wrong_unwind)]
pub fn wrong_unwind() -> unsafe extern "sysv64" fn(i32) -> i32 {
    base::relay_unwind
}
