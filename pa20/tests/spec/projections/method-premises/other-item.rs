trait Duplicate: Sized {
    fn dup(&self) -> Self;
}
impl Duplicate for u32 {
    fn dup(&self) -> Self {
        *self
    }
}
trait Storage {
    type Item;
    type Other;
}
struct Holder<T>(T);
impl<T> Storage for Holder<T> {
    type Item = T;
    type Other = u32;
}
trait Fetch: Storage {
    fn fetch(&self) -> Self::Item
    where
        Self::Other: Duplicate;
}
fn duplicate<T: Duplicate>(value: &T) -> T {
    value.dup()
}
impl<T> Fetch for Holder<T> {
    fn fetch(&self) -> Self::Item
    where
        Self::Other: Duplicate,
    {
        duplicate(&self.0)
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if Holder(42u32).fetch() != 42u32 {
        let _ = fail(0);
    }
}
