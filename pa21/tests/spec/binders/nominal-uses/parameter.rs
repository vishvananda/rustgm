trait Read<'a> {}
impl<'a> Read<'a> for u8 {}
struct Row<T: for<'a> Read<'a>> {
    value: T,
}

fn inspect(_: Row<u16>) {}
fn main() {}
