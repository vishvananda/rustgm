fn mk<'a>(_: &'a mut u8) -> [&'a mut u8; 0] {
    []
}
fn keep<'a>(_: [&'a mut u8; 0]) {}
fn main() {
    let mut x = 0u8;
    let a = mk(&mut x);
    keep(a);
    x = 1;
}
