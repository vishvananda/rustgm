// The family's bound gives the receiver the item `T`, but this
// implementation declares `u8` for every `T`.
trait Iter {
    type Item;
}

trait IntoIter {
    type Item;
    type IntoIter: Iter<Item = Self::Item>;
}

trait Size {
    type ArrayType<T>: IntoIter<Item = T>;
}

struct Array<T, U: Size>(U::ArrayType<T>);

impl<T, U: Size> IntoIter for Array<T, U> {
    type Item = u8;
    type IntoIter = <U::ArrayType<T> as IntoIter>::IntoIter;
}

fn main() {}
