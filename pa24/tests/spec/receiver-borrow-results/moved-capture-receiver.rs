// The automatic `&mut counter` receiver borrow is a unique loan held by a
// closure that also moves `token` out. That closure is `FnOnce` by its body,
// so the loan may escape through its call, as an explicit borrow's may.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Token(u8);

fn spend(token: Token) -> u8 {
    token.0
}

struct Counter {
    value: u8,
}

impl Counter {
    fn slot(&mut self) -> &mut u8 {
        &mut self.value
    }
}

fn main() {
    let mut counter = Counter { value: 1 };
    let token = Token(2);
    let take = || {
        counter.value += spend(token);
        counter.slot()
    };
    let result = take();
    *result += 1;
    check(counter.value == 4);
}
