fn compare(word: &str) -> &'static str {
    let input = (7, word);
    assert_eq!(input, (7, "map"));
    input.1
}
fn main() {
    let _ = compare("map");
}
