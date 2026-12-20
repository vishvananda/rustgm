struct Menu {
    names: Vec<String>,
    special: Option<bool>,
}

impl Menu {
    fn labels(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str).chain(
            self.special
                .iter()
                .filter(|flag| **flag)
                .map(|_| -> &'static str { "Today" }),
        )
    }
}

fn main() {
    let menu = Menu {
        names: vec![String::from("Tea")],
        special: Some(true),
    };
    let mut labels = menu.labels();
    assert_eq!(labels.next(), Some("Tea"));
    assert_eq!(labels.next(), Some("Today"));
    assert_eq!(labels.next(), None);
}
