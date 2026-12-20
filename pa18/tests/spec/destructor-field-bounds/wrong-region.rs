struct Marker<T>(T);
struct Guard<'a, 'b, R, T> {
    owner: &'a R,
    slot: Marker<&'b mut T>,
}
impl<'a, 'b, R: 'a, T: 'a> Drop for Guard<'a, 'b, R, T> {
    fn drop(&mut self) {}
}
fn main() {}
