trait Compare {
    fn compare(left: &Self, right: &Self) -> bool;
}
trait Inspect {
    fn same(&self, other: &Self) -> bool;
}
impl Inspect for &u8 {
    fn same(&self, other: &Self) -> bool {
        **self == **other
    }
}
impl Compare for &u8 {
    fn compare(left: &&u8, right: &&u8) -> bool {
        Inspect::same(left, right)
    }
}
fn main() {
    let left = 5u8;
    let right = 5u8;
    let _ = 1 / (Compare::compare(&&left, &&right) as u8);
}
