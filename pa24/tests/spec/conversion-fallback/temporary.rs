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

impl<T> Convert<[T; 1]> for Single<T> {
    type Error = Single<T>;
    fn convert(self) -> Outcome<[T; 1], Single<T>> {
        Outcome::Ready([self.0])
    }
}

fn main() {
    let mut n = 3u8;
    let list = Single(&mut n);
    let [item] = list.convert().recover(|_| {
        let mut other = 2;
        [&mut other]
    });
    *item += 2;
    let _ = 1 / ((n == 5) as u8);
}
