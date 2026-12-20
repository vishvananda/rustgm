use tokens::{Parser, Tokens, token};

type Input<'a> = Tokens<'a, u8>;

fn pair<'a>(input: &mut Input<'a>) -> Result<u8, ()> {
    let first: &u8 = token.parse_next(input)?;
    let second: &u8 = token.parse_next(input)?;
    Ok(*first + *second)
}

fn main() {
    let data = [4, 5];
    let mut input = Tokens { data: &data };
    assert_eq!(pair(&mut input), Ok(9));
    assert_eq!(pair(&mut input), Err(()));
}
