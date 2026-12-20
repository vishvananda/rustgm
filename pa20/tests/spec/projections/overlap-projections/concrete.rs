trait Storage {
    type Item;
}
struct View<T>(T);
impl<T> Storage for View<&T> {
    type Item = T;
}
impl<T> Storage for View<&mut T> {
    type Item = T;
}
struct Row<S, A = <S as Storage>::Item>
where
    S: Storage<Item = A>,
{
    data: S,
    first: A,
}
type Read<'a, T> = Row<View<&'a T>>;
type Write<'a, T> = Row<View<&'a mut T>>;
impl<'a, T> Read<'a, T> {
    fn rank(&self) -> u32 {
        40
    }
}
impl<'a> Row<View<&'a u32>, u32> {
    fn rank(&self) -> u32 {
        2
    }
}
fn main() {}
