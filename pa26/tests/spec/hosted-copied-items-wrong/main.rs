fn sample<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter()
}

fn main() {
    let items = [7, 9, 10];
    let _ = sample(&items).copied().collect::<Vec<bool>>();
}
