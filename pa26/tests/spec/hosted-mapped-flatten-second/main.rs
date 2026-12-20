fn pass<'a, 'b>(x: (&'a u8, &'b u8)) -> Option<&'b u8> {
    Some(x.1)
}

fn first<'a>(values: &[u8], other: &'a [u8]) -> Option<&'a u8> {
    values.iter().zip(other).map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values, &[4]), Some(&4));
}
