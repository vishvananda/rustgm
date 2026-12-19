trait Sealed {}
trait Erased<'de>: Sealed {
    fn read(&self) -> u8;
}

impl<'de, T: ?Sized + Erased<'de>> Sealed for &mut T {}
impl<'de, T: ?Sized + Erased<'de>> Erased<'de> for &mut T {
    fn read(&self) -> u8 {
        (**self).read()
    }
}

impl Sealed for u8 {}
impl<'de> Erased<'de> for u8 {
    fn read(&self) -> u8 {
        *self
    }
}

fn require<'a, T: Erased<'a>>(input: T) -> u8 {
    input.read()
}

fn pass<'de>(s: &mut dyn Erased<'de>) -> u8 {
    require(s)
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
    let mut value = 37u8;
    check(pass(&mut value) == 37);
}
