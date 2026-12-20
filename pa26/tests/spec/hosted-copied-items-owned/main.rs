fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let items = [String::from("blue")];
    let copied = sample(&items).copied().collect::<Vec<_>>();
    assert_eq!(copied, items);
}
