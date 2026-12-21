struct Token(u8);
fn pass(token: Token) -> Token { token }
fn main() {
    let token = Token(4);
    let _ = pass(token);
    let saved = token;
}
