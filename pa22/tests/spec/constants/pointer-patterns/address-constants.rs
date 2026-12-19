fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
// A raw-pointer constant whose value is an integer address can be a pattern.
// It matches by address equality.
const UNINIT: *mut u8 = 1 as *mut u8;
const NULL: *mut u8 = 0 as *mut u8;
fn classify(pointer: *mut u8) -> u8 {
    match pointer {
        UNINIT => 1,
        NULL => 2,
        _ => 3,
    }
}
// The getrandom 0.2 shape: an associated constant matched through `Self`,
// with a binding for every other address.
struct Weak {
    addr: *mut u8,
}
impl Weak {
    const UNINIT: *mut u8 = 1 as *mut u8;
    fn resolve(&self, fallback: *mut u8) -> *mut u8 {
        match self.addr {
            Self::UNINIT => fallback,
            addr => addr,
        }
    }
}
fn main() {
    let mut value = 7u8;
    let real = &mut value as *mut u8;
    check(classify(1 as *mut u8) == 1);
    check(classify(0 as *mut u8) == 2);
    check(classify(real) == 3);
    let pending = Weak { addr: 1 as *mut u8 };
    check(pending.resolve(real) == real);
    let known = Weak { addr: real };
    check(known.resolve(0 as *mut u8) == real);
}
