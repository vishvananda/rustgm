enum Entry {
    Pair(u32, u32),
    Other(u32),
}

fn select(entry: &mut Entry, skip: bool) -> &mut u32 {
    match entry {
        Entry::Pair(a, _) if *a > 0 => a,
        _ if skip => loop {},
        Entry::Pair(_, b) => b,
        Entry::Other(value) => value,
    }
}
fn main() {}
