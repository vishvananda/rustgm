use tokens::{Parser, Tokens, token};

type Input<'a> = Tokens<'a, u8>;

fn pair<'a>(input: &mut Input<'a>) -> Result<u8, ()> {
    let first = token.parse_next(input)?;
    let second = token.parse_next(input)?;
    Ok(first.wrapping_add(*second))
}

fn main() {
    let data = [4, 5];
    let mut input = Tokens { data: &data };
    assert_eq!(pair(&mut input), Ok(9));
    assert_eq!(pair(&mut input), Err(()));
}
