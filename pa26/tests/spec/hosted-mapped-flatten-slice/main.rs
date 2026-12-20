fn pass(x: &u8) -> &[u8] {
    std::slice::from_ref(x)
}

fn first(values: &[u8]) -> Option<&u8> {
    values.iter().map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values), Some(&5));
}
