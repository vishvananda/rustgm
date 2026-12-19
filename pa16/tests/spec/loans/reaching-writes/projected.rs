// The origin of the reborrow depends on the branch. A later write to
// the projection on its left must leave the right-hand projection intact.
fn pick(left: bool) -> u32 {
    let a = 1;
    let b = 2;
    let c = 4;
    let mut pair = (&a, &b);
    if left {
        pair.0 = &c;
    }
    let chosen = if left { pair.0 } else { pair.1 };
    let view = &*chosen;
    pair.0 = &a;
    *view + *view + *pair.0 + *pair.1
}

fn main() {
    let _ = 1 / ((pick(true) == 11 && pick(false) == 7) as u32);
}
