trait Empty {
    fn empty() -> Self;
}
impl Empty for u8 {
    fn empty() -> Self {
        37
    }
}
trait Element {
    type Item;
}
trait Sequence<T>: Element + Sized {
    type Values: Sequence<T>;
    fn generate<F>(f: F) -> Self::Values
    where
        F: FnMut(usize) -> T;
}

struct Data<T>(T);
impl<T> Element for Data<T> {
    type Item = T;
}
impl<T> Sequence<T> for Data<T>
where
    Self: Element<Item = T>,
{
    type Values = Self;
    fn generate<F>(mut f: F) -> Data<T>
    where
        F: FnMut(usize) -> T,
    {
        Data(f(0))
    }
}
impl<T: Empty> Empty for Data<T> {
    fn empty() -> Self {
        <Self as Sequence<T>>::generate(|_| T::empty())
    }
}

fn main() {
    let value = Data::<u8>::empty();
    let _ = 1 / ((value.0 == 37) as u32);
}
