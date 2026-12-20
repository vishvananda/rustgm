trait Mode {
    type Value<T>;
    fn keep<T>(x: Self::Value<T>) -> Self::Value<T>;
}

struct Emit;

impl Mode for Emit {
    type Value<T> = T;

    fn keep<T>(x: T) -> T {
        x
    }
}

fn run<M: Mode, E>(x: M::Value<E>) -> M::Value<E> {
    M::keep(x)
}

fn main() {
    if run::<Emit, u8>(42) != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
