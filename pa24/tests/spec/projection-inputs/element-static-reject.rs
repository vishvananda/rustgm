trait Raw {
    type Elem;
}
struct Borrow<T>(T);
impl<T> Raw for Borrow<&mut T> {
    type Elem = T;
}
fn visit<T, F: FnOnce(<Borrow<&mut T> as Raw>::Elem)>(input: T, f: F) {
    f(input);
}
fn read<'a>(input: &'a u32) {
    visit(input, |value| {
        let r: &'static u32 = value;
        let _ = 1 / ((*r == 7) as u8);
    });
}
fn main() {
    let data = 7;
    read(&data);
}
