trait Storage {
    type Item;
}
struct View<T>(T);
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
type Mut<'a, T> = Row<View<&'a mut T>>;
struct Slot<T>(T);
fn build<A: Copy, F>(value: A, f: F) -> A
where
    F: FnOnce(Mut<Slot<A>>),
{
    let mut slot = Slot(value);
    f(Row {
        data: View(&mut slot),
        first: Slot(value),
    });
    slot.0
}
fn main() {
    #[cfg(wrong)]
    let result = build(40u32, |row: Mut<Slot<u8>>| {
        row.data.0.0 = row.first.0 + 2;
    });
    #[cfg(not(wrong))]
    let result = build(40u32, |row| {
        row.data.0.0 = row.first.0 + 2;
    });
    println!("{}", result);
}
