struct Token(String);
impl Token {
    fn as_word(&self) -> Option<&str> {
        Some(self.0.as_str())
    }
}
fn scan<'a>(input: &'a [Token]) -> bool {
    let marker = "red";
    let mut previous = None;
    let mut i = 0;
    while i < input.len() {
        if previous == Some(marker) {
            return true;
        }
        let token: &'a Token = &input[i];
        if let Some(word) = token.as_word() {
            previous = Some(word);
        }
        i += 1;
    }
    false
}
fn main() {
    let input = [Token(String::from("red")), Token(String::from("blue"))];
    assert!(scan(&input));
    assert!(!scan(&input[1..]));
}
