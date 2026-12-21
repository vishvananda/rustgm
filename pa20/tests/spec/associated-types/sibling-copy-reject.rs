trait Data { type Item; }
struct Set<T>(T);
impl<T: Data> Set<T> {
    fn first(&self) where T::Item: Copy {}
    fn second(&self, item: &T::Item) -> T::Item { *item }
}
fn main() {}
