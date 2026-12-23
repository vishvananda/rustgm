trait Key<Q> {
    type Item;
}
impl<Q> Key<Q> for u8 {
    type Item = u8;
}

trait Read {
    fn read<'a, 'b>(&self, a: &'a u8, b: &'b u8) -> u8;
}
impl Read for u8 {
    fn read<'a, 'b>(&self, a: &'a u8, b: &'b u8) -> <u8 as Key<&'a &'b u8>>::Item {
        0
    }
}

fn main() {}
