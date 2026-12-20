trait BitAnd<Rhs>: Sized {
    type Output;
    fn bitand(self, other: Rhs) -> Self::Output;
}
struct Bits(u8);
impl<'a> BitAnd<&'a Bits> for &'a Bits {
    type Output = &'a Bits;
    fn bitand(self, other: Self) -> &'a Bits {
        other
    }
}
impl<'a> BitAnd<Bits> for &'a Bits {
    type Output = <&'static Bits as BitAnd<&'static Bits>>::Output;
    fn bitand(self, other: Bits) -> <&'static Bits as BitAnd<&'static Bits>>::Output {
        BitAnd::bitand(self, &other)
    }
}
fn main() {}
