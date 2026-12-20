fn pass(x: &'static u8) -> Option<&'static u8> {
    Some(x)
}

fn first(values: &[u8]) -> Option<&u8> {
    values.iter().map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values), Some(&5));
}
