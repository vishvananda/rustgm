trait BitAnd<Rhs>: Sized {
    type Output;
    fn bitand(self, other: Rhs) -> Self::Output;
}
struct Bits(u8);
impl<'a> BitAnd<&'a Bits> for &'a Bits {
    type Output = Bits;
    fn bitand(self, other: Self) -> Bits {
        Bits(self.0 & other.0)
    }
}
impl<'a> BitAnd<Bits> for &'a Bits {
    type Output = <&'static Bits as BitAnd<&'static Bits>>::Output;
    fn bitand(self, other: Bits) -> <&'static Bits as BitAnd<&'static Bits>>::Output {
        BitAnd::bitand(self, &other)
    }
}
fn main() {
    let a = Bits(7);
    let b = Bits(13);
    let _ = 1 / ((BitAnd::bitand(&a, b).0 == 5u8) as u8);
}
