fn missing<T, F: FnOnce(T) -> bool>(value: Option<T>, f: F) -> bool {
    match value {
        Some(x) => f(x),
        None => true,
    }
}
fn choose<'a>(values: &'a [&'a u8], offset: usize) -> Option<(&'static u8, usize)> {
    let mut best = None;
    for &value in values {
        if missing(best, |(_, current)| offset < current) {
            best = Some((value, offset));
        }
    }
    best
}
fn main() {
    let n = 7u8;
    if let Some((x, _)) = choose(&[&n], 3) {
        let _ = 1 / ((*x == 7) as u8);
    }
}
