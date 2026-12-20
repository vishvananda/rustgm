trait Flow: Sized {
    type Item;
    fn drive<C>(self, c: C) -> C::Result
    where
        C: Unindexed<Self::Item>;
}
trait Consumer<T> {
    type Result;
    fn finish(self) -> Self::Result;
}
trait Unindexed<T>: Consumer<T> {}
trait Producer {
    type Item;
}
struct Part<'a, T, P> {
    slice: &'a [T],
    pred: P,
}
struct Marker<T>(T);
trait Data<T> {}
impl<T> Data<T> for &[T] {}
struct ProducerImpl<'p, T, S, P> {
    slice: S,
    pred: &'p P,
    marker: Marker<fn(&T)>,
}
impl<T, S: Data<T>, P: Fn(&T, &T) -> bool> Producer for ProducerImpl<'_, T, S, P> {
    type Item = S;
}
fn bridge<P: Producer, C: Unindexed<P::Item>>(_p: P, c: C) -> C::Result {
    c.finish()
}
impl<'a, T: 'static, P: Fn(&T, &T) -> bool> Flow for Part<'a, T, P> {
    type Item = &'static [T];
    fn drive<C>(self, c: C) -> C::Result
    where
        C: Unindexed<Self::Item>,
    {
        bridge(
            ProducerImpl {
                slice: self.slice,
                pred: &self.pred,
                marker: Marker(unused::<T> as fn(&T)),
            },
            c,
        )
    }
}
fn unused<T>(_: &T) {}
struct Check;
impl<'a> Consumer<&'a [u8]> for Check {
    type Result = u8;
    fn finish(self) -> u8 {
        9
    }
}
impl<'a> Unindexed<&'a [u8]> for Check {}
fn main() {
    let values = [1u8, 1];
    let p = Part {
        slice: &values,
        pred: |x: &u8, y: &u8| *x == *y,
    };
    let _ = 1 / ((p.drive(Check) == 9) as u8);
}
