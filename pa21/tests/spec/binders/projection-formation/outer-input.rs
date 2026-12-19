trait Reader {
    type Item;
}
impl<'x> Reader for &'x u8 {
    type Item = &'x u8;
}
// `'b` is not bound by the clause, so `&'b L` still needs `L: 'b`.
fn outer<'b, L, R>()
where
    for<'a> &'a L: Reader,
    for<'a> &'a R: Reader<Item = <&'b L as Reader>::Item>,
{
}
fn main() {}
