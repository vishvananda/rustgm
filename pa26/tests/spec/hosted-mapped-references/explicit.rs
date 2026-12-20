struct Word<'a> {
    name: &'a str,
}
struct Words<'a> {
    words: Vec<Word<'a>>,
}
impl<'a> Words<'a> {
    fn get(&self, name: &str) -> Option<&Word<'a>> {
        self.words
            .iter()
            .find(|&w| w.name == name)
            .map(|v| v as &Word<'a>)
    }
}
fn main() {
    let s = String::from("ab");
    let words = Words {
        words: vec![Word { name: &s }],
    };
    assert_eq!(words.get("ab").unwrap().name, "ab");
}
