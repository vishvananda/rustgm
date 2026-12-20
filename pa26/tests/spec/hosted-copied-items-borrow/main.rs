fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let items = [7, 9, 10];
    let borrowed = sample(&items).collect::<Vec<_>>();
    assert_eq!(borrowed, [&7, &9, &10]);
}
