// Replacing the first field leaves the second borrow live.
fn overwrite(left: bool) -> u32 {
    let a = 1;
    let mut b = 2;
    let c = 4;
    let mut pair = (&a, &b);
    if left {
        pair.0 = &c;
    }
    let chosen = if left { pair.0 } else { pair.1 };
    let view = &*chosen;
    pair.0 = &a;
    b = 8;
    *view + *view + *pair.0 + *pair.1
}

fn main() {
    let _ = overwrite(false);
}
