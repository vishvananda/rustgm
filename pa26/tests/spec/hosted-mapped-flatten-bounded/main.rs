fn pass(x: &u8) -> Option<&u8> {
    Some(x)
}

fn first<'a: 'b, 'b>(values: &'a [u8]) -> Option<&'b u8> {
    values.iter().map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values), Some(&5));
}
