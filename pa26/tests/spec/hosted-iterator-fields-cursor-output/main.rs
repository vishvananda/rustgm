fn keep<T>(items: impl Iterator<Item = (T, u8)>) -> impl Iterator<Item = T> {
    items.map(|(k, _)| k)
}

fn main() {
    let values = (0..5).map(|n| (n, 0u8));
    let mut sum = 0;
    for i in keep(values) {
        let _: bool = i;
        sum += i;
    }
    assert_eq!(sum, 10);
}
