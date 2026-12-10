fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

static mut DROP_LOG: u32 = 0;

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            let p = &raw mut DROP_LOG;
            *p = *p * 10 + self.0;
        }
    }
}

macro_rules! scoped_step {
    ($v:expr, $id:expr) => {{
        let x = $v + 1;
        let _g = Guard($id);
        x * 2
    }};
}

fn main() {
    let x = 10u32;
    let a = scoped_step!(x, 1);
    let b = scoped_step!(a, 2);
    check(x == 10);
    check(a == 22);
    check(b == 46);
    check(unsafe { *&raw const DROP_LOG } == 12);
}
