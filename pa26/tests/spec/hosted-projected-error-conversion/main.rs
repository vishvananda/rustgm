trait Fault {}

impl Fault for String {}

trait Input<'a> {
    type Error: Fault;
    fn pull(self) -> Result<Raw, Self::Error>;
}

struct Source;

impl<'a> Input<'a> for Source {
    type Error = String;
    fn pull(self) -> Result<Raw, String> {
        Ok(Raw {
            schema: 1,
            cards: vec![3, 4],
        })
    }
}

struct Raw {
    schema: u32,
    cards: Vec<u32>,
}

fn convert<E: Fault>(schema: u32, card: u32) -> Result<u32, E> {
    Ok(schema + card)
}

fn parse<'a, D: Input<'a>>(source: D) -> Result<Vec<u32>, D::Error>
where
    D::Error: From<String>,
{
    let raw = source.pull()?;
    let cards = raw
        .cards
        .into_iter()
        .map(|card| convert::<String>(raw.schema, card))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cards)
}

fn main() {
    assert_eq!(parse(Source).unwrap(), vec![4, 5]);
}
