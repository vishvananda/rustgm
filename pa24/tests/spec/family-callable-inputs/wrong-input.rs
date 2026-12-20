trait Mode {
    type Value<T>;
    fn combine<T, U, V, F: FnOnce(T, U) -> V>(
        x: Self::Value<T>,
        y: Self::Value<U>,
        f: F,
    ) -> Self::Value<V>;
}

fn combine<M: Mode, E>(x: M::Value<E>, y: M::Value<E>) -> M::Value<E> {
    M::combine(x, y, |a: u8, b: u8| a + b)
}

fn main() {}
