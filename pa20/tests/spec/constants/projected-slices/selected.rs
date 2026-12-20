trait Leaf: 'static {}
trait Stem: Leaf {}
trait Source: 'static {
    type Item: Stem;
}
trait Pack: 'static {
    type Input: Source;
    const ALL: &'static [<Self::Input as Source>::Item];
}
impl Leaf for u8 {}
impl Stem for u8 {}
struct Provider;
impl Source for Provider {
    type Item = u8;
}
struct Bytes;
impl Pack for Bytes {
    type Input = Provider;
    const ALL: &'static [u8] = &[10, 32];
}
fn main() {
    let x = Bytes::ALL;
    let _ = 1 / ((x[0] + x[1] == 42) as u8);
}

