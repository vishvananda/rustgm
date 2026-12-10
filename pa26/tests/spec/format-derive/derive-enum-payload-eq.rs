fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Message<T> {
    Empty,
    Code(u16),
    Named { id: u8, payload: T },
}

fn main() {
    let a: Message<u32> = Message::Empty;
    let b = Message::Code(200);
    let c = Message::Named { id: 3, payload: 99u32 };
    let d = c.clone();
    let e = Message::Named { id: 4, payload: 99u32 };
    check(a == Message::Empty);
    check(a != b);
    check(b == Message::Code(200));
    check(b != Message::Code(201));
    check(c == d);
    check(c != e);
}
