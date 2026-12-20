fn visit<T, F>(value: T, make: F)
where
    F: for<'a> FnOnce(&'a T) -> Box<dyn Iterator<Item = u32> + Send + Sync + 'a>,
{
    #[cfg(not(escape))]
    let mut iter = std::convert::identity::<Box<dyn Iterator<Item = _>>>(make(&value));
    #[cfg(escape)]
    let mut iter = std::convert::identity::<Box<dyn Iterator<Item = _> + 'static>>(make(&value));
    println!("{}", iter.next().unwrap());
}
fn main() {
    visit([42u32], |values| Box::new(values.iter().copied()));
}
