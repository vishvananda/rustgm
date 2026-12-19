// The closure captures only `pair.left` by mutable borrow and returns that
// loan through its `FnOnce` call. The other field stays free while the
// result is live.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Pair {
    left: u8,
    right: u8,
}

fn take<'a, F: FnOnce() -> &'a mut u8>(f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut pair = Pair { left: 1, right: 2 };
    let left = take(|| &mut pair.left);
    *left += 10;
    pair.right += 1;
    check(*left == 11);
    check(pair.left == 11 && pair.right == 3);
}
