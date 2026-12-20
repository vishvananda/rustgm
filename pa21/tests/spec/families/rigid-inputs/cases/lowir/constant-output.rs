trait Mode {
    type Value<T>;
    fn keep<T>(x: Self::Value<T>) -> Self::Value<T>;
}

struct Discard;

impl Mode for Discard {
    type Value<T> = ();

    fn keep<T>(_: ()) {}
}

fn main() {
    Discard::keep(())
}
