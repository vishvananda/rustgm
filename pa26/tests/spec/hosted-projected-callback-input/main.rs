trait Fact {
    type Value;
}
struct Row;
impl Fact for Row {
    type Value = Vec<u32>;
}

struct Input(u32);
trait Read<T: Fact> {
    fn get(self) -> T::Value;
}
impl Read<Row> for &Input {
    fn get(self) -> Vec<u32> {
        vec![self.0, self.0 + 1]
    }
}
fn visit<T: Fact, A: Read<T>, F: Fn(T::Value) -> u32>(a: A, f: F) -> u32 {
    f(a.get())
}
fn visit_all<T: Fact, A: Read<T>, I: IntoIterator<Item = A>, F: Fn(Vec<T::Value>) -> u32>(
    items: I,
    f: F,
) -> u32 {
    f(items.into_iter().map(|a| a.get()).collect())
}
fn second<T: Copy>(row: &[T]) -> T {
    row[1]
}
fn main() {
    let items = [Input(2), Input(5)];
    let one = visit(&items[0], |row| second(&row));
    let two = visit_all(items.iter(), |rows| second(&rows[1]));
    #[cfg(wrong)]
    let _ = visit(&items[0], |row| second::<bool>(&row) as u32);
    println!("{one} {two}");
}
