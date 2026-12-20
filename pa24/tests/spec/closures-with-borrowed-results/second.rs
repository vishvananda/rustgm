enum Result<T, E> {
    Ok(T),
    Err(E),
}
struct Compiled<'a> {
    name: &'a u32,
    source: &'a u32,
    bias: u32,
}
impl<'a> Compiled<'a> {
    fn new(name: &'a u32, source: &'a u32, config: &u32) -> Result<Self, ()> {
        Result::Ok(Self {
            name,
            source,
            bias: *config,
        })
    }
}
fn build<E>(
    owner: (u32, u32),
    make: impl for<'a, 'b> FnOnce(&'a u32, &'b u32) -> Result<Compiled<'a>, E>,
) -> u32 {
    match make(&owner.0, &owner.1) {
        Result::Ok(c) => *c.name + *c.source + c.bias,
        Result::Err(_) => 0,
    }
}
struct Store {
    config: u32,
}
impl Store {
    fn make(&self) -> u32 {
        build((1, 1), |name, source| -> Result<Compiled<'_>, ()> {
            Compiled::new(source, source, &self.config)
        })
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let store = Store { config: 40 };
    if store.make() != 42 {
        let _ = fail(0);
    }
}
