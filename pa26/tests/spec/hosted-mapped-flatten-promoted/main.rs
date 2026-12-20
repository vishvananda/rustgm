fn pass(_x: &u8) -> Option<&'static u8> {
    Some(&5)
}

fn first(values: &[u8]) -> Option<&'static u8> {
    values.iter().map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values), Some(&5));
}
