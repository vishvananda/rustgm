fn pass<'a, 'b>(x: (&'a u8, &'b u8)) -> Option<&'a u8> {
    Some(x.0)
}

fn first<'a, 'b>(values: &'a [u8], other: &'b [u8]) -> Option<&'b u8> {
    values.iter().zip(other).map(pass).flatten().next()
}

fn main() {
    let values = [5u8, 7];
    assert_eq!(first(&values, &[4]), Some(&5));
}
