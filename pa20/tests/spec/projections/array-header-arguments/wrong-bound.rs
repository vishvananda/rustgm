trait Array {
    type Item;
}
trait Marker {}
impl Marker for u16 {}
impl<T: Marker> Array for [T; 1] {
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

fn main() {
    let rows: Rows<[_; 1]> = collect(7u8);
    let _ = 1 / ((rows.0 == 7) as u8);
}
