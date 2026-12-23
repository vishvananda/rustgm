fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[repr(C)]
struct PairC {
    a: i32,
    b: i64,
}

unsafe extern "C" {
    fn pa45_combine_pair(p: PairC, scale: i32) -> PairC;
    fn pa45_sum_varargs(count: i32, ...) -> i32;
}

fn main() {
    let out = unsafe { pa45_combine_pair(PairC { a: 6, b: 100 }, 7) };
    check(out.a == 42);
    check(out.b == 106);
    let total = unsafe { pa45_sum_varargs(4, 10i32, 20i32, 30i32, 5i32) };
    check(total == 65);
}
