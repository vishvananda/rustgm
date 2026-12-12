fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait IntoIterator {
    type IntoIter;
    fn into_iter(self) -> Self::IntoIter;
}
trait Iterator: Sized {
    type Item;
    fn take(self) -> Self::Item;
    fn fold<B, F>(self, init: B, mut fold: F) -> B
    where
        F: FnMut(B, Self::Item) -> B,
    {
        fold(init, self.take())
    }
}
fn flatten<T: IntoIterator, B>(
    fold: &mut impl FnMut(B, T::IntoIter) -> B,
) -> impl FnMut(B, T) -> B + '_ {
    move |acc, item| fold(acc, item.into_iter())
}
struct Bucket(u8);
struct Left(u8);
struct Right(u8);
struct One(Left);
struct Two(Right);
impl IntoIterator for Left {
    type IntoIter = Bucket;
    fn into_iter(self) -> Bucket {
        check(self.0 == 7);
        Bucket(self.0)
    }
}
impl IntoIterator for Right {
    type IntoIter = Bucket;
    fn into_iter(self) -> Bucket {
        check(9 == 9);
        Bucket(9)
    }
}
impl Iterator for One {
    type Item = Left;
    fn take(self) -> Left {
        self.0
    }
}
impl Iterator for Two {
    type Item = Right;
    fn take(self) -> Right {
        self.0
    }
}
fn apply<I: Iterator, B, F>(iter: I, acc: B, mut fold: F) -> B
where
    I::Item: IntoIterator,
    F: FnMut(B, <I::Item as IntoIterator>::IntoIter) -> B,
{
    iter.fold(acc, flatten(&mut fold))
}
fn code(value: u8) -> u8 {
    let first = apply(One(Left(value)), 3, |_acc, bucket: Bucket| {
        check(bucket.0 == 7);
        bucket.0
    });
    let second = apply(Two(Right(value)), 9, |_acc, bucket: Bucket| {
        check(bucket.0 == 9);
        bucket.0
    });
    first;
    second
}

fn main() {
    check(code(7) == 9);
}
