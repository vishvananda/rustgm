fn labels(names: Vec<String>) -> impl Iterator<Item = (u32, String)> {
    let values = |kind, words: Vec<String>| words.into_iter().map(move |word| (kind, word));
    values(4, names).chain(values(false, Vec::new()))
}

fn main() {
    let mut iter = labels(vec![String::from("held")]);
    let first = iter.next().unwrap();
    assert_eq!(first.0, 4);
    assert_eq!(first.1, "held");
}
