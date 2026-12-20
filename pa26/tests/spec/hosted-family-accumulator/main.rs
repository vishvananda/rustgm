use std::vec::Vec;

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

fn run<M: Mode, T>(x: M::Value<T>) -> M::Value<Vec<T>> {
    let mut start = M::generate(Vec::new);
    start = M::combine(start, x, |mut acc, item| {
        acc.push(item);
        acc
    });
    start
}

fn main() {
    println!("{}", run::<Emit, u8>(42)[0]);
}
