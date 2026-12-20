use core::iter::FromIterator;
trait Sequence<T> {
    type Output: FromIterator<T>;
}
trait Transform<T, U> {
    type Target: Sequence<U>;
}
type Mapped<L, T, U> = <<L as Transform<T, U>>::Target as Sequence<U>>::Output;
struct Data<T>(Vec<T>);
impl<T> Sequence<T> for Data<T> {
    type Output = Vec<T>;
}
impl<T, U> Transform<T, U> for Data<T> {
    type Target = Data<U>;
}
impl<T> IntoIterator for Data<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

fn combine<T, B, U, F>(mut lhs: Data<B>, mut rhs: Data<T>, mut f: F) -> Mapped<Data<B>, B, U>
where
    Data<B>: Transform<B, U>,
    Data<T>: IntoIterator<Item = T>,
    F: FnMut(B, <Data<T> as IntoIterator>::Item) -> U,
    T: Copy,
    B: Copy,
{
    let mut left_count = 0;
    let mut right_count = 0;
    let left_position = &mut left_count;
    let right_position = &mut right_count;
    let left_array_iter = lhs.0.iter_mut();
    let right_array_iter = rhs.0.iter_mut();
    // The adapter passes T where the callback names Data<T>::Item.
    FromIterator::from_iter(left_array_iter.zip(right_array_iter).map(|(l, r)| {
        let left_value = *l;
        let right_value = *r;
        *left_position += 1;
        *right_position += 1;
        f(left_value, right_value)
    }))
}

fn main() {
    let values = combine(Data(vec![2u8]), Data(vec![21i32]), |x, y| i32::from(x) * y);
    assert_eq!(values, [42]);
}
