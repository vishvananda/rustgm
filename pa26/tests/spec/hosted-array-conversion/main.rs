fn clean(text: &str) -> String {
    text.trim().to_string()
}

fn pair(words: Vec<String>) -> Option<(String, String)> {
    let [first, second]: [_; 2] = words.try_into().ok()?;
    Some((clean(&first), clean(&second)))
}

fn main() {
    let single = |words: Vec<String>| -> Option<String> {
        let [word] = words.try_into().ok()?;
        #[cfg(wrong_slice)]
        let _: &[u8] = &word;
        Some(clean(&word))
    };
    assert_eq!(single(vec![String::from(" one ")]).as_deref(), Some("one"));
    assert_eq!(single(vec![]), None);
    let words = vec![String::from(" two"), String::from("three ")];
    assert_eq!(single(words.clone()), None);
    assert_eq!(
        pair(words),
        Some((String::from("two"), String::from("three")))
    );
}
