// A closure whose body moves a capture out is `FnOnce` whatever bound it
// meets. Its call consumes it, so it may also hand out the unique loan it
// holds on another capture.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Token(u8);

fn spend(token: Token) -> u8 {
    token.0
}

fn main() {
    let mut first = 1u8;
    let cursor = &mut first;
    let token = Token(4);
    let take = || {
        *cursor += spend(token);
        &mut *cursor
    };
    let result = take();
    *result += 1;
    check(first == 6);
}
