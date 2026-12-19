mod generic {
    pub trait Access<'de> {
        fn read(&mut self) -> u8;
    }
    impl<'de, A: ?Sized + Access<'de>> Access<'de> for &mut A {
        fn read(&mut self) -> u8 {
            (**self).read()
        }
    }
}

trait Access<'de> {
    fn take(&mut self) -> u8;
}

impl<'de> Access<'de> for u8 {
    fn take(&mut self) -> u8 {
        *self += 1;
        *self
    }
}

impl<'de> generic::Access<'de> for &mut (dyn Access<'de> + '_) {
    fn read(&mut self) -> u8 {
        (**self).take()
    }
}

fn twice<'de, A: generic::Access<'de>>(mut a: A) -> u8 {
    a.read() + a.read()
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
    let mut n = 7u8;
    let mut object: &mut dyn Access<'_> = &mut n;
    check(twice(&mut object) == 17);
    check(n == 9);
}
