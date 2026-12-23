use tokens::{Parser, Tokens, token};

pub fn escape<'a>(input: &mut Tokens<'a, u8>) -> Result<&'static u8, ()> {
    let borrowed: &u8 = token.parse_next(input)?;
    Ok(borrowed)
}
