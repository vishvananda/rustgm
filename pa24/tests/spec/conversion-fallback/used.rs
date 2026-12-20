struct Single<T>(T);

enum Outcome<T, E> {
    Ready(T),
    Failed(E),
}

impl<T, E> Outcome<T, E> {
    fn recover<F: FnOnce(E) -> T>(self, op: F) -> T {
        match self {
            Self::Ready(value) => value,
            Self::Failed(error) => op(error),
        }
    }
}

trait Convert<U>: Sized {
    type Error;
    fn convert(self) -> Outcome<U, Self::Error>;
}

trait Build<T>: Sized {
    type Err;
    fn build(value: T) -> Outcome<Self, Self::Err>;
}

impl<T, U: Build<T>> Convert<U> for T {
    type Error = U::Err;
    fn convert(self) -> Outcome<U, Self::Error> {
        U::build(self)
    }
}

impl<T> Build<Single<T>> for [T; 1] {
    type Err = Single<T>;
    fn build(value: Single<T>) -> Outcome<Self, Single<T>> {
        Outcome::Ready([value.0])
    }
}

fn main() {
    let mut n = 3u8;
    let list = Single(&mut n);
    let [item] = list.convert().recover(|error| {
        let _ = error;
        loop {}
    });
    *item += 2;
    let _ = 1 / ((n == 5) as u8);
}
