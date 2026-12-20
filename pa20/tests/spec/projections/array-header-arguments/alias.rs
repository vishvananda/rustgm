trait Array {
    type Item;
}
impl<T> Array for [T; 1] {
    type Item = T;
}

struct Rows<A: Array>(A::Item);

trait Make<T> {
    fn make(value: T) -> Self;
}
impl<A: Array> Make<A::Item> for Rows<A> {
    fn make(value: A::Item) -> Self {
        Rows(value)
    }
}

fn collect<T, R: Make<T>>(value: T) -> R {
    R::make(value)
}

type Slot<T> = Rows<[T; 1]>;

fn main() {
    let rows: Slot<_> = collect(7u8);
    let _ = 1 / ((rows.0 == 7) as u8);
}
