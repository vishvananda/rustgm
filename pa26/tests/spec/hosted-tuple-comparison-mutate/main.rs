fn main() {
    let mut word = String::from("x");
    let label = &word;
    assert_eq!((4, label.as_str()), (4, "x"));
    word.clear();
    assert_eq!(label.as_str(), "x");
}
