use std::path::Path;

trait Visitor<'a> {
    type Value;
    fn parse<E: From<()>>(self, v: &'a [u8]) -> Result<Self::Value, E>;
}

struct Parser;

impl<'a> Visitor<'a> for Parser {
    #[cfg(not(escape))]
    type Value = &'a Path;
    #[cfg(escape)]
    type Value = &'static Path;

    fn parse<E: From<()>>(self, v: &'a [u8]) -> Result<Self::Value, E> {
        std::str::from_utf8(v)
            .map(AsRef::as_ref)
            .map_err(|_| E::from(()))
    }
}

fn main() {
    let bytes = [b'h', b'o', b'm', b'e'];
    let parsed: Result<_, ()> = Parser.parse(&bytes);
    assert_eq!(parsed.unwrap(), Path::new("home"));
    let bad: Result<_, ()> = Parser.parse(&[255]);
    assert!(bad.is_err());
}
