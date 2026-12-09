#[repr(C)]
pub struct Pair {
    real: f64,
    word: u64,
}

unsafe extern "sysv64" {
    fn host_mix(value: Pair) -> Pair;
    fn host_variadic(tag: i32, ...) -> i32;
    fn report_imports(direct: Pair, indirect: Pair, var_direct: i32, var_indirect: i32);
    fn check_exports();
}

#[unsafe(no_mangle)]
pub extern "sysv64" fn rust_mix(mut value: Pair) -> Pair {
    value.real += 3.0;
    value.word += 30;
    value
}

#[unsafe(no_mangle)]
pub extern "sysv64-unwind" fn rust_unwind_abi(mut value: Pair) -> Pair {
    value.real += 4.0;
    value.word += 40;
    value
}

fn call_mix(invoke: unsafe extern "sysv64" fn(Pair) -> Pair, value: Pair) -> Pair {
    unsafe { invoke(value) }
}

fn call_variadic(invoke: unsafe extern "sysv64" fn(i32, ...) -> i32) -> i32 {
    unsafe { invoke(10, 11i32, 3.25f64) }
}

fn main() {
    let direct = unsafe { host_mix(Pair { real: 1.0, word: 5 }) };
    let indirect = call_mix(host_mix, Pair { real: 2.0, word: 6 });
    let var_direct = unsafe { host_variadic(10, 17i32, 2.5f64) };
    let var_indirect = call_variadic(host_variadic);
    unsafe {
        report_imports(direct, indirect, var_direct, var_indirect);
        check_exports();
    }
}
