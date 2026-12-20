fn pick<'a, 'b>(input: Option<&'a Vec<&'b u8>>) -> &'static [&'b u8] {
    input.and_then(|x| Some(x)).map_or(&[], |v| v.as_slice())
}

fn main() {
    let value = 8;
    let choices = vec![&value];
    assert_eq!(*pick(Some(&choices))[0], 8);
}
