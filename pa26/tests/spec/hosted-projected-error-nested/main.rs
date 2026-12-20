trait Fault {}

impl Fault for String {}

trait Input<'de> {
    type Error: Fault;
    fn pull(self) -> Result<Raw, Self::Error>;
}

trait Load<'de>: Sized {
    fn deserialize<D: Input<'de>>(source: D) -> Result<Self, D::Error>;
}

struct Source;

impl<'de> Input<'de> for Source {
    type Error = String;
    fn pull(self) -> Result<Raw, String> {
        Ok(Raw {
            title: String::from("deck"),
            schema: 2,
            cards: vec![RawCard {
                name: String::from("alpha"),
            }],
        })
    }
}

struct Raw {
    schema: u32,
    cards: Vec<RawCard>,
    title: String,
}

impl<'de> Load<'de> for Raw {
    fn deserialize<D: Input<'de>>(source: D) -> Result<Self, D::Error> {
        source.pull()
    }
}

struct RawCard {
    name: String,
}

struct Card {
    number: u32,
    name: String,
}

struct Cards {
    title: String,
    cards: Vec<Card>,
}

fn convert<E: Fault>(schema: u32, card: RawCard) -> Result<Card, E> {
    Ok(Card {
        number: schema,
        name: card.name,
    })
}

impl<'de> Load<'de> for Cards {
    fn deserialize<D>(source: D) -> Result<Self, D::Error>
    where
        D: Input<'de>,
    {
        let raw = Raw::deserialize(source)?;
        let cards = raw
            .cards
            .into_iter()
            .map(|card| convert(raw.schema, card))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            title: raw.title,
            cards,
        })
    }
}

fn main() {
    let deck = Cards::deserialize(Source).unwrap();
    assert_eq!(deck.title, "deck");
    assert_eq!(deck.cards[0].number, 2);
    assert_eq!(deck.cards[0].name, "alpha");
}
