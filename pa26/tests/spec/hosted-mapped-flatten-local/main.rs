fn pass(x: &u8) -> Option<&u8> {
    Some(x)
}

fn first(_values: &[u8]) -> Option<&u8> {
    let inner = [4u8];
    inner.iter().map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values), Some(&4));
}
