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
    M::combine(M::generate(Vec::new), x, |mut acc, item| {
        acc.push(item);
        acc
    })
}

fn count<M: Mode>() -> M::Value<usize> {
    let [a, b, c] = [
        M::generate(Vec::new),
        M::generate(|| vec![3u8, 5]),
        M::generate(Vec::new),
    ];
    let n = M::combine(a, b, |a, b| a.len() + b.len());
    M::combine(n, c, |n, c| n + c.len())
}

fn main() {
    println!("{:?} {}", run::<Emit, i16>(-7), count::<Emit>());
}
