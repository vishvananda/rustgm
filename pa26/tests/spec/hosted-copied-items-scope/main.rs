fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let copied = {
        let items = [7, 9, 10];
        sample(&items).copied().collect::<Vec<_>>()
    };
    assert_eq!(copied, [7, 9, 10]);
}
