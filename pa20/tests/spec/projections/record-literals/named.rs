trait Build {
    type Record;
}
struct Source;
struct Record<T> {
    item: T,
}
impl Build for Source {
    type Record = Record<u8>;
}
fn finish<T: Build<Record = Record<u8>>>(value: u8) -> T::Record {
    T::Record { item: value }
}
fn main() {
    let rec = finish::<Source>(42);
    let _ = 1 / ((rec.item == 42) as u8);
}
