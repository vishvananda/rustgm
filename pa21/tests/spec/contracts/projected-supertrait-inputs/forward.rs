trait Accept<T> {
    fn accept(&mut self, value: T);
}
trait HasInput {
    type Input;
}
trait Receiver: HasInput + for<'a> Accept<&'a Self::Input> {}
trait Entry: Receiver<Input = Self> + Sized {}
trait Source {
    type Item: Entry;
}
fn apply<'a, T: Accept<&'a T>>(receiver: &mut T, item: &'a T) {
    receiver.accept(item);
}
fn push<S: Source>(receiver: &mut S::Item, item: &S::Item) {
    apply(receiver, item);
}
struct Rows;
impl Source for Rows {
    type Item = u8;
}
impl<'a> Accept<&'a u8> for u8 {
    fn accept(&mut self, value: &'a u8) {
        *self = *value;
    }
}
impl Receiver for u8 {}
impl HasInput for u8 {
    type Input = u8;
}
impl Entry for u8 {}
fn main() {
    let mut x = 0u8;
    push::<Rows>(&mut x, &42u8);
    let _ = 1 / ((x == 42) as u8);
}
