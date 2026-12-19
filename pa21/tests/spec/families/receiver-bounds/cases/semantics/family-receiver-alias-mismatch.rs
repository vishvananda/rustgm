// The family's declared bound implements `IntoIter`, so its `IntoIter`
// result stays rigid: it is not the blanket impl's `Self`.
trait Iter {
    type Item;
    fn next(&mut self) -> Step<Self::Item>;
}

enum Step<T> {
    Item(T),
    Done,
}

trait IntoIter {
    type Item;
    type IntoIter: Iter<Item = Self::Item>;
    fn into_iter(self) -> Self::IntoIter;
}

impl<I: Iter> IntoIter for I {
    type Item = I::Item;
    type IntoIter = I;
    fn into_iter(self) -> I {
        self
    }
}

trait Size {
    type ArrayType<T: Copy>: IntoIter<Item = T>;
}

fn convert<T: Copy, U: Size>(x: U::ArrayType<T>) -> U::ArrayType<T> {
    IntoIter::into_iter(x)
}

fn main() {}
