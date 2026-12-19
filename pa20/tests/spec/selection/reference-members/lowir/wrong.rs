struct Row(u8);
trait Source {
    fn view(&self) -> &Row;
}
impl Source for Row {
    fn view(&self) -> &Row {
        self
    }
}
impl Row {
    fn new<B: Source>(inner: &B) -> &Self {
        inner.view()
    }
}
trait Stream {
    type Slice;
}
impl<'i> Stream for &'i Row {
    type Slice = &'i Row;
}
trait Update: Stream {
    fn update(self, inner: Self::Slice) -> Self;
}
impl Update for &Row {
    fn update(self, inner: Self::Slice) -> Self {
        let _different: &u16 = inner;
        Row::new(inner)
    }
}
fn main() {
    let first = Row(1);
    let second = Row(42);
    let _ = 1 / ((first.update(&second).0 == 42) as u8);
}
