fn main() {
    let word = String::from("map");
    let label = &word;
    assert_eq!((7, label.as_str()), (7, "map"));
    assert!(((7, label.as_str()), 0.5) < ((7, "set"), 1.0));
}
