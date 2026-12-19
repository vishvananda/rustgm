struct Filter<T, F>(T, F);

fn filter<T, F: FnMut(&T) -> bool>(n: T, f: F) -> Filter<T, F> {
    Filter(n, f)
}

fn main() {
    let colors = || {
        let bits = 7u8;
        filter(6, |&m| bits & (1 << m) != 0)
    };
    let _ = (colors().1)(&1usize);
}
