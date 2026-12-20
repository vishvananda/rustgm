struct Source<T>(T);

struct Row<T>(T);

trait Store<T> {
    fn new(value: T) -> Self;
}

impl<T> Store<T> for Row<T> {
    fn new(value: T) -> Self {
        Row(value)
    }
}

trait Feed: Sized {
    type Item;
    fn collect<C: Store<Self::Item>>(self) -> C;
}

impl<T> Feed for Source<T> {
    type Item = T;
    fn collect<C: Store<Self::Item>>(self) -> C {
        C::new(self.0)
    }
}

impl<T> Row<T> {
    fn replace(&mut self, value: T) {
        self.0 = value;
    }
}

fn check(row: &Row<(u8, &[u8])>) {
    let (key, values) = row.0;
    let _ = 1 / ((key == 2) as u8);
    let _ = values;
}

fn slice<T>(values: &[T]) -> &[T] {
    values
}

fn main() {
    let mut row = Source((1, slice(&[]))).collect::<Row<_>>();
    {
        let temp = [3u8];
        row.replace((2, &temp));
    }
    check(&row);
}
