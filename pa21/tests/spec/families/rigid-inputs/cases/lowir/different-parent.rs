trait Mode {
    type Value<T>;

    fn keep<T>(value: Self::Value<T>) -> Self::Value<T>;
}

fn crossed<M: Mode, N: Mode, E>(x: M::Value<E>) -> N::Value<E> {
    N::keep(x)
}

fn main() {}
