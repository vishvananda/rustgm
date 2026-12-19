enum Entry {
    Number(u8),
    Empty,
}

enum Maybe<T> {
    Some(T),
    None,
}

struct Table;

impl Table {
    fn first(&self) -> &'static Entry {
        &Entry::Number(42)
    }
}

fn read<T, F: FnOnce() -> Maybe<T>>(f: F) -> Maybe<T> {
    f()
}

fn lookup(table: &Table) -> Maybe<(u32, &'static u8)> {
    let found = read(|| match table.first() {
        Entry::Number(n) => Maybe::Some((1, n)),
        Entry::Empty => Maybe::None,
    });
    found
}

fn main() {
    let _ = Entry::Empty;
    match lookup(&Table) {
        Maybe::Some((1, &42)) => {}
        _ => {
            let _ = fail(0);
        }
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
