extern crate base;

fn observed_pair(real: f64, code: u64) -> base::Pair {
    let echo: extern "sysv64" fn(base::Pair) -> base::Pair = base::echo_pair;
    echo(base::Pair { real, code })
}

#[unsafe(no_mangle)]
pub extern "C" fn echo_real(real: f64, code: u64) -> f64 {
    observed_pair(real, code).real
}

#[unsafe(no_mangle)]
pub extern "C" fn echo_code(real: f64, code: u64) -> u64 {
    observed_pair(real, code).code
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

// The candidate needs only native code, not a second exported type graph.
fn main() {}
