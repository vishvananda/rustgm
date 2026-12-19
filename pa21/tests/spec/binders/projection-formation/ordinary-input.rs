trait Reader {
    type Item;
}
impl<'x> Reader for &'x u8 {
    type Item = &'x u8;
}
fn ordinary<'b, L, R>()
where
    for<'a> &'a L: Reader,
    R: Reader<Item = <&'b L as Reader>::Item>,
{
}
fn main() {}
