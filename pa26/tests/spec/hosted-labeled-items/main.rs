struct Labeled<T> {
    tag: u32,
    data: T,
}
impl<T> Labeled<T> {
    fn value(&self) -> &T {
        &self.data
    }
    fn tag(&self) -> u32 {
        self.tag
    }
}
impl<T: IntoIterator> Labeled<T> {
    fn split(self) -> impl Iterator<Item = Labeled<T::Item>> {
        self.data.into_iter().map(move |data| Labeled {
            tag: self.tag,
            data,
        })
    }
}
fn label<T>(mut f: impl FnMut(&u8) -> Option<T>) -> Option<Labeled<T>> {
    f(&2).map(|data| Labeled { tag: 12, data })
}
fn main() {
    let group = label(|_| Some(vec![8, 5, 8])).unwrap();
    let tag = group.tag();
    let entries: Vec<_> = group.split().collect();
    assert_eq!(
        entries
            .iter()
            .map(|item| {
                #[cfg(wrong)]
                let _: &str = item.value();
                *item.value()
            })
            .collect::<Vec<_>>(),
        [8, 5, 8]
    );
    assert!(entries.iter().all(|item| item.tag() == tag));
}
