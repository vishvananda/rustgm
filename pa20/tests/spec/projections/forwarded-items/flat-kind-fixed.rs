trait Values {
    type Item;
    fn first(self) -> Self::Item;
    fn chain<I: IntoValues<Element = Self::Item>>(self, values: I) -> (Self::Item, I::Element)
    where
        Self: Sized,
    {
        (self.first(), values.into_values().first())
    }
}
trait IntoValues {
    type Element;
    type Iter: Values<Item = Self::Element>;
    fn into_values(self) -> Self::Iter;
}
impl<I: Values> IntoValues for I {
    type Element = I::Item;
    type Iter = I;
    fn into_values(self) -> I {
        self
    }
}
struct One<T>(T);
struct Flat<I>(I);
impl<T> Values for One<T> {
    type Item = T;
    fn first(self) -> T {
        self.0
    }
}
impl<I: Values, U: Values> Values for Flat<I>
where
    I::Item: IntoValues<Iter = U, Element = U::Item>,
{
    type Item = U::Item;
    fn first(self) -> U::Item {
        self.0.first().into_values().first()
    }
}
enum Kind<T = u8> {
    A,
    B,
    Seen(T),
}
fn main() {
    let pair = Flat(One(One(Kind::<u16>::A))).chain(One(Kind::<u16>::B));
    let _ = 1
        / (match pair {
            (Kind::A, Kind::B) => 1,
            _ => 0,
        });
}
