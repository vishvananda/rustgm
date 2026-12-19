fn first<'a, T, F: FnMut(&'a T) -> bool>(items: &'a [T], mut f: F) -> bool {
    f(&items[0])
}

fn main() {
    // The inner closure borrows the outer closure's parameter. Its elements
    // must be static, even though the parameter itself is a short borrow.
    let names = [["first", "second"]];
    let apart = |a: &[&'static str], b: &[&'static str]| a[0] != b[1];
    let different = first(&names, |n| first(&names, |o| apart(n, o)));
    if !different {
        let _ = fail(0);
    }
}

fn fail(n: u8) -> u8 {
    1 / n
}
