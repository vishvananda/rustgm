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
    type Value<T> = T;

    fn generate<T, F: FnOnce() -> T>(f: F) -> T {
        f()
    }

    fn combine<T, U, V, F: FnOnce(T, U) -> V>(
        x: Self::Value<T>,
        y: Self::Value<U>,
        f: F,
    ) -> Self::Value<V> {
        f(x, y)
    }
}

fn run<M: Mode, T>(x: M::Value<T>) -> M::Value<Buffer<T>> {
    let mut start = M::generate(Buffer::new);
    start = M::combine(start, x, |mut acc, item| {
        acc.push(true);
        acc
    });
    start
}

fn main() {
    match run::<Emit, u8>(42) {
        Buffer::Filled(42) => (),
        _ => {
            let _ = fail(0);
        }
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
