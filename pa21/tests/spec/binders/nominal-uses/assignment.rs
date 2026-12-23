trait Read<'a> {}
impl<'a> Read<'a> for u8 {}
struct Row<T: for<'a> Read<'a>> {
    value: T,
}

fn make<T>() -> T {
    loop {}
}

fn inspect() {
    let mut row = make::<Row<_>>();
    row.value = 6u16;
}
fn main() {}
