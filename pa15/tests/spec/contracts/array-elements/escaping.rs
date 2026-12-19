enum Entry<T> {
    Present(T),
    Absent,
}

fn keep<'a>(left: Entry<&'a u32>, right: Entry<&u32>) -> [Entry<&'a u32>; 2] {
    let pair = [left, right];
    pair
}

fn main() {
    let _ = keep(Entry::Absent, Entry::Present(&42));
}
