enum Entry<T> {
    Present(T),
    Absent,
}

fn sum(left: Entry<&u32>, right: Entry<&u32>) -> u32 {
    let pair = [left, right];
    let a = match &pair[0] {
        Entry::Present(n) => **n,
        _ => 0,
    };
    match &pair[1] {
        Entry::Present(n) => a + **n,
        _ => a,
    }
}

fn main() {
    let both = sum(Entry::Present(&17), Entry::Present(&25));
    let one = sum(Entry::Absent, Entry::Present(&42));
    let _ = 1 / ((both == 42 && one == 42) as u32);
}
