fn select(
    value: Option<Box<dyn Iterator<Item = u32> + Send + Sync>>,
) -> Box<dyn Iterator<Item = u32> + Send + Sync> {
    if let Some(iter) = value {
        Box::new(iter.skip(1))
    } else {
        #[cfg(not(wrong))]
        let iter = None.into_iter();
        #[cfg(wrong)]
        let iter = None::<u8>.into_iter();
        Box::new(iter)
    }
}
fn main() {
    let result = select(Some(Box::new([0, 42].into_iter()))).next().unwrap();
    let empty = select(None).next().unwrap_or(0);
    println!("{}", result + empty);
}
