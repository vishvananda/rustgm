fn main() {
    let id: u64 = 7;
    let mut word = String::from("map");
    let label = word.as_str();
    assert_eq!((id, label), (7, "map"));
    assert_eq!((7, "map"), (id, label));
    assert_ne!((7, "set"), (id, label));
    assert!((7, label) < (7, "set"));
    assert!((7, "arm") <= (id, label));
    word.push_str("s");
    assert_eq!(word, "maps");
}
