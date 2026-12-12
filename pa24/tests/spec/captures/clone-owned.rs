fn needs<T: Clone>(_: T) {}
fn main() {
    let x = 7u8;
    needs(move || x);
}
