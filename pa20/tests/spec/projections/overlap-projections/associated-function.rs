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
    fn rank() -> u32 {
        40
    }
}
impl<'a, T> Write<'a, T> {
    fn rank() -> u32 {
        2
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let first = 1u32;
    let mut second = 2u32;
    let a: Read<'_, u32> = Row {
        data: View(&first),
        first,
    };
    let b: Write<'_, u32> = Row {
        data: View(&mut second),
        first: 3,
    };
    if Read::<u32>::rank() + Write::<u32>::rank() != 42 {
        let _ = fail(0);
    }
}
