struct Deferred<F>(F);

fn wrap<F: FnMut(u32) -> R, R>(f: F) -> Deferred<F> {
    Deferred(f)
}

fn read<F: FnMut(u32) -> R, R>(mut wrapped: Deferred<F>) -> R {
    (wrapped.0)(10)
}

#[derive(Copy, Clone)]
struct Entry(u32);

fn main() {
    let make = |tag| wrap(move |x| (tag, x));
    let a = make(Entry(4));
    let b = make(Entry(5));
    let x = read(a);
    let y = read(b);
    let _ = 1 / ((x.0.0 == 4 && x.1 == 10 && y.0.0 == 5) as i32);
}
