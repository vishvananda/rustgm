fn take<I, O: From<u8>, E>(n: u8) -> impl Fn((I, usize)) -> Result<((I, usize), O), E> {
    move |i| Ok((i, n.into()))
}
fn tag<I, O: From<u8> + PartialEq, E: Default>(
    pattern: O,
    n: u8,
) -> impl Fn((I, usize)) -> Result<((I, usize), O), E> {
    move |input: (I, usize)| {
        take(n)(input).and_then(|(i, o)| {
            if pattern == o {
                Ok((i, o))
            } else {
                Err(E::default())
            }
        })
    }
}
fn main() {
    let out: Result<((u8, usize), u16), u8> = tag(42u16, 42)((1u8, 2));
    println!("{}", out.unwrap().1);
}
