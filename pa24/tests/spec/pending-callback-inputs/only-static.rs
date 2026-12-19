trait Read {
    type Item;
    fn get(&mut self) -> Self::Item;
}

struct Byte(u8);
impl Read for Byte {
    type Item = u8;
    fn get(&mut self) -> u8 {
        self.0
    }
}

trait Accept<T> {
    fn accept(&self, x: T) -> bool;
}

struct Nonzero;
impl Accept<&'static u8> for Nonzero {
    fn accept(&self, x: &'static u8) -> bool {
        *x != 0
    }
}

struct Checked<I, P>(I, P);
impl<I: Read, P: for<'a> Accept<&'a I::Item>> Read for Checked<I, P> {
    type Item = I::Item;
    fn get(&mut self) -> I::Item {
        let x = self.0.get();
        if !self.1.accept(&x) {
            let _ = fail(0);
        }
        x
    }
}

struct Mapped<I, F, U>(I, F, U);
impl<I: Read, F: FnMut(I::Item) -> U, U: Copy> Read for Mapped<I, F, U> {
    type Item = U;
    fn get(&mut self) -> U {
        self.2 = (self.1)(self.0.get());
        self.2
    }
}

struct Reader<I>(I);
impl<I: Read> Reader<I> {
    fn read(&mut self) -> I::Item {
        self.0.get()
    }
}

fn main() {
    let checked = Checked(Byte(6), Nonzero);
    let mapped = Mapped(checked, |n: u8| n as u16 * 7, 0u16);
    let mut reader = Reader(mapped);
    if reader.read() != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
