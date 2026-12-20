fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let items = [7, 9, 10];
    let cloned = sample(&items).cloned().collect::<Vec<_>>();
    assert_eq!(cloned, items);
}
