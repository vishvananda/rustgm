fn needs<T: Clone>(_: T) {}
fn main() {
    let mut x = 0u8;
    needs(|| {
        x += 1;
        x
    });
}
