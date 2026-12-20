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
    let value = Source(7);
    let result = Load(sample(&value)).read();
    let _ = result;
}
