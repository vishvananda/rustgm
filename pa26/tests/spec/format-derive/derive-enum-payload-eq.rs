fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(Copy, Clone)]
enum Message<T> {
    Empty,
    Code(u16),
    Named { id: u8, payload: T },
}

fn assert_copy<T: Copy + Clone>() {}

fn tag(m: Message<u32>) -> u32 {
    match m {
        Message::Empty => 0,
        Message::Code(c) => c as u32,
        Message::Named { id, payload } => (id as u32) * 1000 + payload,
    }
}

fn main() {
    assert_copy::<Message<u32>>();
    let a: Message<u32> = Message::Empty;
    let b = Message::Code(200);
    let c = Message::Named { id: 3, payload: 99u32 };
    let d = c;
    check(tag(a) == 0);
    check(tag(b) == 200);
    check(tag(c) == 3099);
    check(tag(d) == 3099);
}
