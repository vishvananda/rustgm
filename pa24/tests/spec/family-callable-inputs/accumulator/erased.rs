enum Buffer<T> {
    Empty,
    Filled(T),
}

impl<T> Buffer<T> {
    fn new() -> Self {
        Self::Empty
    }

    fn push(&mut self, value: T) {
        *self = Self::Filled(value);
    }
}

trait Mode {
    type Value<T>;

    fn generate<T, F: FnOnce() -> T>(f: F) -> Self::Value<T>;

    fn combine<T, U, V, F: FnOnce(T, U) -> V>(
        x: Self::Value<T>,
        y: Self::Value<U>,
        f: F,
    ) -> Self::Value<V>;
}

struct Emit;

impl Mode for Emit {
    type Value<T> = ();

    fn generate<T, F: FnOnce() -> T>(f: F) -> () {
        let _ = f;
    }

    fn combine<T, U, V, F: FnOnce(T, U) -> V>(
        x: Self::Value<T>,
        y: Self::Value<U>,
        f: F,
    ) -> Self::Value<V> {
        let _ = (f, x, y);
    }
}

fn main() {
    let start = Emit::generate(Buffer::new);
    Emit::combine(start, (), |mut acc: Buffer<u8>, item: u8| {
        acc.push(item);
        acc
    });
}
