// Moving `token` out makes the closure `FnOnce`, so it cannot be passed
// where `FnMut` is required, whatever it returns.
struct Token(u8);

fn spend(token: Token) -> u8 {
    token.0
}

fn call<'a, F: FnMut() -> &'a mut u8>(mut f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut first = 1u8;
    let cursor = &mut first;
    let token = Token(4);
    let result = call(|| {
        *cursor += spend(token);
        &mut *cursor
    });
    *result += 1;
}
