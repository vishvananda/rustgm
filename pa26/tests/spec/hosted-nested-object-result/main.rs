#[derive(Clone)]
struct Value(u32);
impl Value {
    fn try_iter(&self) -> Result<std::option::IntoIter<Value>, u32> {
        if self.0 == 2 {
            Err(self.0)
        } else {
            Ok(Some(self.clone()).into_iter())
        }
    }
}
fn visit<T, F>(value: T, make: F) -> u32
where
    T: Send + Sync + 'static,
    F: for<'a> Fn(&'a T) -> Box<dyn Iterator<Item = Value> + Send + Sync + 'a>
        + Send
        + Sync
        + 'static,
{
    let mut it = make(&value);
    it.next().unwrap().0 + it.next().unwrap().0
}
fn main() {
    let values = vec![Value(40), Value(2)];
    let owned = visit(values.clone(), |values| {
        Box::new(values.iter().flat_map(|v| match v.try_iter() {
            Ok(iter) => Box::new(iter) as Box<dyn Iterator<Item = Value> + Send + Sync>,
            Err(error) => Box::new(Some(Value(error)).into_iter())
                as Box<dyn Iterator<Item = Value> + Send + Sync>,
        })) as Box<dyn Iterator<Item = Value> + Send + Sync>
    });
    let borrowed = visit(values, |values| {
        Box::new(values.iter().flat_map(|v| {
            #[cfg(escape)]
            let local = v.clone();
            #[cfg(escape)]
            let v = &local;
            Box::new(std::iter::once(v).cloned()) as Box<dyn Iterator<Item = Value> + Send + Sync>
        })) as Box<dyn Iterator<Item = Value> + Send + Sync>
    });
    println!("{}", owned);
    println!("{}", borrowed);
}
