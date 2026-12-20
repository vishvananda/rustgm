enum Step {
    Key(String),
    Index(usize),
}
fn index(path: &[Step]) -> Option<&'static usize> {
    (|| {
        let [Step::Index(index), ..] = path else {
            return None;
        };
        Some(index)
    })()
}
fn main() {}
