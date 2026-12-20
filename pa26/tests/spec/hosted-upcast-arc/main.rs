use std::sync::Arc;
fn main() {
    #[cfg(not(marker))]
    let value: Arc<dyn Iterator<Item = u32> + Send + Sync> = Arc::new(Some(42u32).into_iter());
    #[cfg(marker)]
    let value: Arc<dyn Iterator<Item = u32>> = Arc::new(Some(42u32).into_iter());
    let iter: Arc<dyn Iterator<Item = _> + Send> = value;
    println!("{}", iter.size_hint().0 + 41);
}
