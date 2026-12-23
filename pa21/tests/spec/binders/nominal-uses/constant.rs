trait Read<'a> {}
impl<'a> Read<'a> for u8 {}
impl Read<'static> for u16 {}
struct Row<T: for<'a> Read<'a>> {
    value: T,
}

const EMPTY: [Row<u16>; 0] = [];
fn main() {}
