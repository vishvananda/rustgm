struct Deferred<F>(F);

fn wrap<F: FnMut(u32) -> R, R>(f: F) -> Deferred<F> {
    Deferred(f)
}

fn read<F: FnMut(u32) -> R, R>(mut wrapped: Deferred<F>) -> R {
    (wrapped.0)(10)
}

fn main() {
    let make = |tag| wrap(move |x| (tag, x));
    let a = make(4u32);
    let b = make(false);
    let x = read(a);
    let y = read(b);
    let _ = 1 / ((x.0 == 4 && x.1 == 10 && y.0 == 5) as i32);
}
