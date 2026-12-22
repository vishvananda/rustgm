fn compare<T: Clone + std::fmt::Debug + PartialEq>(items: &[T]) {
    for item in items {
        let result: Result<T, String> = Ok(item.clone());
        assert_eq!(result.as_ref(), Ok(item));
        assert_eq!(Ok(item), result.as_ref());
    }
}

fn main() {
    compare(&[Some(1u8), None, Some(3)]);
}
