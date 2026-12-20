trait Mode {
    type Value<T>;

    fn combine<T, U, V, F: FnOnce(T, U) -> V>(
        x: Self::Value<T>,
        y: Self::Value<U>,
        f: F,
    ) -> Self::Value<V>;
}

struct Emit;

impl Mode for Emit {
    type Value<T> = T;

    fn combine<T, U, V, F: FnOnce(T, U) -> V>(
        x: Self::Value<T>,
        y: Self::Value<U>,
        f: F,
    ) -> Self::Value<V> {
        f(x, y)
    }
}

trait OutputMode {
    type Error: Mode;
}

struct Keep;

impl OutputMode for Keep {
    type Error = Emit;
}

trait Merge {
    fn merge(self, other: Self) -> Self;
}

impl Merge for u8 {
    fn merge(self, other: Self) -> Self {
        self + other
    }
}

type Item<O, E> = <<O as OutputMode>::Error as Mode>::Value<E>;

fn run<O: OutputMode, E: Merge>(x: Item<O, E>, y: Item<O, E>) -> Item<O, E> {
    O::Error::combine(x, y, |a, b| a.merge(b))
}

fn main() {
    if run::<Keep, u8>(20, 22) != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
