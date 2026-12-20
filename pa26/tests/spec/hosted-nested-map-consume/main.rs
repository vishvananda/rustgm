fn labels(names: Vec<String>) -> impl Iterator<Item = (String, String)> {
    let values = |kind, words: Vec<String>| words.into_iter().map(move |word| (kind, word));
    values(String::from("card"), names).chain(values(String::from("other"), Vec::new()))
}

fn main() {
    let mut iter = labels(vec![String::from("held")]);
    let first = iter.next().unwrap();
    assert_eq!(first.0, "card");
    assert_eq!(first.1, "held");
}
