fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let items = [7, 9, 10];
    let copied = sample(&items).copied().collect::<Vec<_>>();
    let _: u16 = copied[1];
    assert_eq!(copied, items);
}
