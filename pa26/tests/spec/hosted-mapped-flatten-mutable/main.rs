fn pass(x: &mut u8) -> Option<&mut u8> {
    Some(x)
}

fn first(values: &mut [u8]) -> Option<&mut u8> {
    values.iter_mut().map(pass).flatten().next()
}

fn main() {
    let mut values = [5u8, 7];
    *first(&mut values).unwrap() += 1;
    assert_eq!(values[0], 6);
}
