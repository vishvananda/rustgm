trait Read {
    type Item;
    fn read(self) -> Self::Item;
}

struct Source<T>(T);

impl<T> Read for Source<T> {
    type Item = T;
    fn read(self) -> T {
        self.0
    }
}

fn sample<T>(item: &T) -> impl Read<Item = &T> {
    Source(item)
}

struct Load<R>(R);

impl<'a, T: Copy + 'a, R: Read<Item = &'a T>> Read for Load<R> {
    type Item = T;
    fn read(self) -> T {
        *self.0.read()
    }
}

fn main() {
    let value = 7;
    // The item bound holds while the integer width is still open.
    let result = Load(sample(&value)).read();
    check(result == 7);
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(n: u8) -> u8 {
    1 / n
}
