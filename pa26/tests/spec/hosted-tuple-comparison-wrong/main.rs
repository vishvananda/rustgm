fn main() {
    let word = String::from("map");
    let label = &word;
    assert_eq!((7, label.as_str()), (false, "map"));
}
