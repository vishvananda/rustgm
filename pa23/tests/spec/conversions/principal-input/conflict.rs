trait Named<T> {
    fn name(&self, x: T) -> T;
}
struct Mine;
impl Named<u8> for Mine {
    fn name(&self, x: u8) -> u8 {
        x + 100
    }
}
fn object<T>(n: &dyn Named<T>, x: T) -> T {
    n.name(x)
}
fn main() {
    let inferred = object(&Mine, 4u16);
    let explicit = object(&Mine, 4u8);
    let _check = 1 / ((inferred == 104 && explicit == 104) as u8);
}
