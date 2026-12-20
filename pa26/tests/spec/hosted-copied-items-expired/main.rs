fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let source = {
        let items = [1, 2, 3];
        sample(&items).copied()
    };
    assert_eq!(source.collect::<Vec<_>>(), [1, 2, 3]);
}
