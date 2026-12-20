fn pass(x: &u8) -> Option<&u8> {
    Some(x)
}

fn first(values: &[u8]) -> Option<&u8> {
    values
        .iter()
        .map(pass as fn(&u8) -> Option<&u8>)
        .flatten()
        .next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values), Some(&5));
}
