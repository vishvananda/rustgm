struct Token(String);
impl Token {
    fn as_word(&self) -> Option<&str> {
        Some(self.0.as_str())
    }
}
fn scan<'a>(input: &'a [Token]) -> bool {
    let mut previous = None;
    let i = 0;
    if i < input.len() {
        if previous == Some("red") {
            return true;
        }
        let token: &'a Token = &input[i];
        if let Some(word) = token.as_word() {
            previous = Some(word);
        }
        return previous == Some("red");
    }
    false
}
fn main() {
    let input = [Token(String::from("red")), Token(String::from("blue"))];
    assert!(scan(&input));
    assert!(!scan(&input[1..]));
}
