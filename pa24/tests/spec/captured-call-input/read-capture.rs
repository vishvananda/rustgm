fn numeric(i: &u8) -> (&u8, u8) {
    (i, *i)
}

fn run<I, O, F: FnMut(I) -> (I, O)>(i: I, mut f: F) -> (I, O) {
    f(i)
}

fn test<'i>(source: &u8, i: &'i u8) -> (&'i u8, u8) {
    let s = source;
    run(i, |i| {
        (|x, i| {
            let _ = numeric(x);
            numeric(i)
        })(s, i)
    })
}

fn main() {
    let (i, n) = test(&9, &21);
    let _ = 1u32 / ((*i + n == 42) as u32);
}
