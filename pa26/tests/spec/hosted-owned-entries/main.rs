use std::borrow::Cow;

struct Pairs<'k, 'v>(Vec<(&'k str, Value<'v>)>);

enum Value<'v> {
    Missing,
    Number(Cow<'v, u8>),
}

impl Value<'_> {
    fn own(self) -> u8 {
        match self {
            Self::Missing => 0,
            Self::Number(n) => n.into_owned(),
        }
    }
}

impl<'k, 'v> Pairs<'k, 'v> {
    fn owned<'o>(self) -> Pairs<'k, 'o> {
        let values = self.0.into_iter();
        Pairs(
            values
                .map(|(key, value)| (key, Value::Number(Cow::Owned(value.own()))))
                .collect(),
        )
    }

    fn empty<'o>(self) -> Pairs<'k, 'o> {
        Pairs(
            self.0
                .into_iter()
                .map(|(key, _)| (key, Value::Missing))
                .collect(),
        )
    }

    #[cfg(escape)]
    fn borrowed<'o>(self) -> Pairs<'k, 'o> {
        Pairs(
            self.0
                .into_iter()
                .map(|(key, value)| (key, value))
                .collect(),
        )
    }

    #[cfg(escape_key)]
    fn permanent<'o>(self) -> Pairs<'static, 'o> {
        Pairs(
            self.0
                .into_iter()
                .map(|(key, value)| (key, Value::Number(Cow::Owned(value.own()))))
                .collect(),
        )
    }
}

fn convert(key: &str) -> Pairs<'_, 'static> {
    let local = 9;
    let contents = Pairs(vec![(key, Value::Number(Cow::Borrowed(&local)))]);
    contents.owned()
}

fn main() {
    let name = String::from("k");
    let mut empty: Pairs<'_, 'static> = convert(&name).empty();
    let (key, value) = empty.0.pop().unwrap();
    assert_eq!(key, "k");
    assert_eq!(value.own(), 0);
    let mut result = convert(&name);
    let (key, value) = result.0.pop().unwrap();
    assert_eq!(key, "k");
    assert_eq!(value.own(), 9);
}
