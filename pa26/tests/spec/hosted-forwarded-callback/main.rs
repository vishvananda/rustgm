#[inline(never)]
fn direct(f: &dyn Fn(u64) -> bool) -> bool {
    f(1)
}

#[inline(never)]
fn through_iterator(f: &dyn Fn(u64) -> bool) -> bool {
    vec![2, 3].into_iter().any(f)
}

fn main() {
    let n = std::hint::black_box(3u64);
    let matches = |x| x == n;
    let a = direct(&matches);
    let b = through_iterator(&matches);
    println!("{a} {b}");
}
