fn keep(x: u8) -> u8 {
    x
}
fn main() {
    let _values = [1u8, 2].into_iter().map(keep as _);
}
