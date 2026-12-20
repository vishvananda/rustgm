#[derive(Clone, Copy)]
struct Key(u8);

impl Key {
    fn fallback(self) -> Option<&'static str> {
        if self.0 == 0 { None } else { Some("fixed") }
    }
}

struct Label {
    key: Key,
    name: Option<String>,
}

enum Entry {
    Fixed(Key),
    Custom(Label),
    Empty,
}

fn describe(entry: &Entry) -> String {
    let selected = match entry {
        Entry::Fixed(key) => key.fallback(),
        Entry::Custom(label) => label.name.as_deref().or_else(|| label.key.fallback()),
        Entry::Empty => None,
    };
    #[cfg(escape)]
    let _: Option<&'static str> = selected;
    selected.unwrap_or("empty").into()
}

fn main() {
    let label = Label {
        key: Key(1),
        name: Some("local".into()),
    };
    assert_eq!(describe(&Entry::Custom(label)), "local");
    let unnamed = Label {
        key: Key(1),
        name: None,
    };
    assert_eq!(describe(&Entry::Custom(unnamed)), "fixed");
    assert_eq!(describe(&Entry::Fixed(Key(1))), "fixed");
    assert_eq!(describe(&Entry::Empty), "empty");
}
