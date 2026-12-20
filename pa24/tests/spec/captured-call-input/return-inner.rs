fn numeric(i: &u8) -> (&u8, u8) {
    (i, *i)
}

fn run<I, O, F: FnMut(I) -> (I, O)>(i: I, mut f: F) -> (I, O) {
    f(i)
}

fn test<'i>(i: &'i u8) -> (&'i u8, u8) {
    run(i, |i| {
        let n = 2;
        (|a, _b| numeric(a))(&n, i)
    })
}

fn main() {
    let (i, n) = test(&21);
    let _ = 1u32 / ((*i + n == 42) as u32);
}
