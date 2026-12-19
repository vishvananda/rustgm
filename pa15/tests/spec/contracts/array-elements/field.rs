struct Entry<'a> {
    value: &'a u32,
}

fn sum(left: Entry<'_>, right: Entry<'_>) -> u32 {
    let pair = [left, right];
    *pair[0].value + *pair[1].value
}

fn main() {
    let n = sum(Entry { value: &17 }, Entry { value: &25 });
    let _ = 1 / ((n == 42) as u32);
}
