struct Filter<T, F>(T, F);

fn filter<T, F: FnMut(&T) -> bool>(n: T, f: F) -> Filter<T, F> {
    Filter(n, f)
}

fn main() {
    let bits = 7u8;
    // The call below determines the predicate's input type after the
    // outer closure has returned the predicate and its captured borrow.
    let colors = || filter(6, |&m| bits & (1 << m) != 0);
    let mut result = colors();
    if !(result.1)(&1usize) || (result.1)(&result.0) {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
