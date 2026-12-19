enum Entry {
    Number(u8),
    Empty,
}

fn read<T, F: FnOnce() -> T>(f: F) -> T {
    f()
}

fn lookup(table: &Entry) -> &'static u8 {
    let found = read(|| match table {
        Entry::Number(n) => n,
        Entry::Empty => &0,
    });
    found
}

fn main() {
    let _ = Entry::Empty;
    let _ = lookup(&Entry::Number(42));
}
