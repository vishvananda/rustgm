trait Read<'a> {}
impl<'a> Read<'a> for u8 {}
struct Row<T: for<'a> Read<'a>> {
    value: T,
}

struct Record<T>(Row<T>);
fn main() {}
