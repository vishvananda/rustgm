trait Source { type Item; fn next(&mut self) -> Self::Item; }
struct One<T>(T);
impl<T: Copy> Source for One<T> { type Item = T; fn next(&mut self) -> T { self.0 } }
struct Map<S, F>(S, F);
impl<U, S: Source, F: FnMut(S::Item) -> U> Source for Map<S, F> {
    type Item = U;
    fn next(&mut self) -> U { (self.1)(self.0.next()) }
}
fn map<S: Source>(s: S) -> impl Source<Item = S::Item> { Map(s, |x| x) }
fn main() {
    let n = 9u8;
    let item: &u8 = map(One(&n)).next();
    let result = *item;
}
