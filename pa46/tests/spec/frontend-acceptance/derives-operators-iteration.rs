fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(Copy, Clone, PartialEq, Eq)]
struct Point {
    x: u32,
    y: u32,
}

fn sum_with<F: Fn(u32) -> u32>(items: &[u32], f: F) -> u32 {
    let mut acc = 0u32;
    let mut i = 0usize;
    while i < items.len() {
        acc += f(items[i]);
        i += 1;
    }
    acc
}

fn main() {
    let p = Point { x: 3u32, y: 4u32 };
    let q = p;
    let r = Point { x: 3u32, y: 5u32 };
    check(p == q);
    check(p != r);
    let bias = 2u32;
    let data = [1u32, 2, 3, 4];
    check(sum_with(&data, |v| v * 3 + bias) == 38);
}
