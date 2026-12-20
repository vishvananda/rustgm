struct Page<'a, T>(&'a [T]);

impl<'a, T> Page<'a, T> {
    fn values(&self) -> impl Iterator<Item = &'a T> + '_ {
        self.0.iter()
    }
}

fn main() {
    let items = vec![1, 2];
    let page = Page(&items);
    assert_eq!(page.values().copied().collect::<Vec<_>>(), items);
}
