use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    One,
    Two,
    Three,
    Rich,
}

struct Table {
    a: BTreeSet<String>,
    b: BTreeSet<String>,
    c: BTreeSet<String>,
    full: BTreeMap<String, BTreeSet<u32>>,
}

impl Table {
    fn entries(self) -> impl Iterator<Item = (Kind, String, BTreeSet<u32>)> {
        let empty = |kind, values: BTreeSet<String>| {
            values
                .into_iter()
                .map(move |value| (kind, value, BTreeSet::new()))
        };
        empty(Kind::One, self.a)
            .chain(empty(Kind::Two, self.b))
            .chain(empty(Kind::Three, self.c))
            .chain(
                self.full
                    .into_iter()
                    .map(|(name, set)| (Kind::Rich, name, set)),
            )
    }
}

fn main() {
    let mut a = BTreeSet::new();
    a.insert(String::from("first"));
    let table = Table {
        a,
        b: BTreeSet::new(),
        c: BTreeSet::new(),
        full: BTreeMap::new(),
    };
    let values: Vec<_> = table.entries().collect();
    assert_eq!(values[0].0, Kind::One);
    assert_eq!(values[0].1, "first");
    assert!(values[0].2.is_empty());
}
