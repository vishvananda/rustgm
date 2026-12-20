enum Step {
    Key(String),
    Index(usize),
}
fn check(path: &[Step]) -> bool {
    (|| {
        let [_, _, _, Step::Index(index), suffix @ ..] = path else {
            return None;
        };
        (*index == suffix.len()).then_some(())
    })()
    .is_some()
}
fn main() {
    assert!(!check(&[]));
    assert!(check(&[
        Step::Index(0),
        Step::Index(0),
        Step::Index(1),
        Step::Index(1),
        Step::Key(String::from("tail"))
    ]));
}
