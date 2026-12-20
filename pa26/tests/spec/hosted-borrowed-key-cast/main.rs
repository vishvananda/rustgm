use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
struct Names<'a> {
    entries: Arc<BTreeMap<Cow<'a, str>, u32>>,
}
impl<'a> Names<'a> {
    #[cfg(not(escape))]
    fn iter(&self) -> impl Iterator<Item = (&str, u32)> {
        self.entries
            .iter()
            .map(|(key, value)| (key as &str, *value))
    }

    #[cfg(escape)]
    fn iter(&self) -> impl Iterator<Item = (&'static str, u32)> {
        self.entries
            .iter()
            .map(|(key, value)| (key as &str, *value))
    }
}
fn main() {
    let mut entries = BTreeMap::new();
    entries.insert(Cow::Owned(String::from("ab")), 40);
    let names = Names {
        entries: Arc::new(entries),
    };
    let (name, count) = names.iter().next().unwrap();
    println!("{}", name.len() + count as usize);
}
