fn first<'a, T, F: FnMut(&'a T) -> bool>(items: &'a [T], mut f: F) -> bool {
    f(&items[0])
}

fn main() {
    let local = 5u8;
    let rows = [[&local]];
    let compare = |a: &[&'static u8], b: &[&u8]| *a[0] == *b[0];
    let _ = first(&rows, |n| first(&rows, |o| compare(n, o)));
}
