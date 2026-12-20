use std::collections::BTreeMap;

struct Card {
    name: String,
    index: u32,
}

fn names(cards: &[Card]) -> BTreeMap<&str, Option<&Card>> {
    let mut names = BTreeMap::new();
    for card in cards {
        names
            .entry(card.name.as_str())
            .and_modify(|found| *found = None)
            .or_insert(Some(&Card {
                name: String::from("bad"),
                index: 4,
            }));
    }
    names
}

fn main() {
    let cards = [
        Card {
            name: String::from("tea"),
            index: 1,
        },
        Card {
            name: String::from("cake"),
            index: 2,
        },
        Card {
            name: String::from("tea"),
            index: 3,
        },
    ];
    let index = names(&cards);
    assert_eq!(index["cake"].unwrap().index, 2);
    assert!(index["tea"].is_none());
}
