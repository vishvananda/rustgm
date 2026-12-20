enum Maybe<T> {
    Empty,
    Present(T),
}

trait Mode {
    type Value<T>;

    fn generate<T, F: FnOnce() -> T>(f: F) -> Self::Value<T>;
}

struct Emit;

impl Mode for Emit {
    type Value<T> = T;

    fn generate<T, F: FnOnce() -> T>(f: F) -> T {
        f()
    }
}

fn empty<M: Mode, E>() -> M::Value<Maybe<E>> {
    M::generate(|| Maybe::Empty)
}

fn main() {
    match empty::<Emit, u8>() {
        Maybe::Empty => {}
        Maybe::Present(_) => {
            let _ = fail(0);
        }
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
