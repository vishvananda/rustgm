trait Read<'a> {}
impl<'a> Read<'a> for u8 {}
struct Row<T: for<'a> Read<'a>> {
    value: T,
}

fn make<T>() -> T {
    loop {}
}

fn inspect() {
    let row: Row<_> = make();
    let _: u16 = row.value;
}
fn main() {}
