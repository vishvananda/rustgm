trait S<T> {
    fn read(&self) -> T;
}
struct W;
impl S<u8> for W {
    fn read(&self) -> u8 {
        4
    }
}
fn main() {
    let _x: &dyn S<_> = &W;
}
