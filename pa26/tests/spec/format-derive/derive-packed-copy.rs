fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[repr(packed)]
#[derive(Copy, Clone)]
struct Packed {
    head: u8,
    tail: u32,
}

fn assert_copy<T: Copy + Clone>() {}

fn main() {
    assert_copy::<Packed>();
    let a = Packed { head: 5, tail: 70000 };
    let b = a;
    let h = b.head;
    let t = b.tail;
    check(h == 5);
    check(t == 70000);
    let h2 = a.head;
    check(h2 == 5);
}
