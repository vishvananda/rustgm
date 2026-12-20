struct Bytes([u8; 2]);
impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

fn sized<T>(_: impl AsRef<T>) {}

fn main() {
    let values = Bytes([11, 12]);
    sized(&values);
}
