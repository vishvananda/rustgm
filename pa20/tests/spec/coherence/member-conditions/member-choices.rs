trait Erase {
    type Repr;
}

struct Handle;
impl Erase for u8 {
    type Repr = u8;
}
impl Erase for Handle {
    type Repr = Handle;
}

trait Write {
    fn write(&self) -> u8;
}
impl<T: Erase<Repr = Handle>> Write for T {
    fn write(&self) -> u8 {
        1
    }
}
impl Write for u8 {
    fn write(&self) -> u8 {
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
    check(Handle.write() == 1);
    check(42u8.write() == 2);
}
