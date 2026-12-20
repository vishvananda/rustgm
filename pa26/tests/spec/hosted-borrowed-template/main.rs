use std::sync::Arc;
struct Compiled<'a> {
    name: &'a str,
    source: &'a str,
    bias: usize,
}
impl<'a> Compiled<'a> {
    fn new(name: &'a str, source: &'a str, config: &usize) -> Result<Self, ()> {
        Ok(Self {
            name,
            source,
            bias: *config,
        })
    }
}
struct Loaded(usize);
impl Loaded {
    fn try_new<E>(
        owner: (Arc<str>, Box<str>),
        make: impl for<'a> FnOnce(&'a (Arc<str>, Box<str>)) -> Result<Compiled<'a>, E>,
    ) -> Result<Self, E> {
        let c = make(&owner)?;
        Ok(Self(c.name.len() + c.source.len() + c.bias))
    }
}
struct Store {
    config: usize,
}
impl Store {
    fn make(&self, name: Arc<str>, source: String) -> Result<Arc<Loaded>, ()> {
        Loaded::try_new(
            (name, source.into_boxed_str()),
            |(name, source)| -> Result<_, ()> {
                #[cfg(escape)]
                let local = String::from("x");
                #[cfg(escape)]
                let name = &local;
                Compiled::new(name, source, &self.config)
            },
        )
        .map(Arc::new)
    }
}
fn main() {
    let store = Store { config: 40 };
    println!(
        "{}",
        store.make(Arc::from("a"), String::from("b")).unwrap().0
    );
}
