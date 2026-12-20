struct Deferred<F>(F);

fn wrap<F: FnMut(u32) -> R, R>(f: F) -> Deferred<F> {
    Deferred(f)
}

fn read<F: FnMut(u32) -> R, R>(mut wrapped: Deferred<F>) -> R {
    (wrapped.0)(10)
}

fn main() {
    let mut a = wrap(move |x| (4u32, x));
    let mut b = wrap(move |x| (5u32, x));
    let x = (a.0)(10);
    let y = (b.0)(10);
    let _ = 1 / ((x.0 == 4 && x.1 == 10 && y.0 == 5) as i32);
}
