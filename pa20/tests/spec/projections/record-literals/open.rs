trait Build {
    type Record;
}
fn finish<T: Build>(value: u8) -> T::Record {
    T::Record { item: value }
}
fn main() {}
