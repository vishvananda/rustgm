fn main() {
    let names = vec![String::from("held")];
    let values = |kind, words: Vec<String>| words.into_iter().map(move |word| (kind, word));
    let mut iter = values(4u32, names).chain(values(5, Vec::new()));
    let first = iter.next().unwrap();
    assert_eq!(first.0, 4);
    assert_eq!(first.1, "held");
}
