trait Read<T> {
    fn read(&self) -> T;
}
impl Read<u8> for u8 {
    fn read(&self) -> u8 {
        *self
    }
}

trait Kind {
    fn kind(self) -> u8;
}

impl<T> Kind for &T {
    fn kind(self) -> u8 {
        1
    }
}

impl<T> Kind for &(dyn Read<T> + '_) {
    fn kind(self) -> u8 {
        2
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    let n = 42u8;
    let erased: &dyn Read<u8> = &n;
    check(erased.read() == 42);
    check(Kind::kind(&n) == 1);
    check(Kind::kind(erased) == 2);
}
