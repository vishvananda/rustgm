trait Query {
    fn read(&self) -> u32;
}
struct Count(u32);
impl Query for Count {
    fn read(&self) -> u32 {
        self.0
    }
}
struct Ask(u32);
fn total(query: &dyn Query, ask: &Ask) -> u32 {
    query.read() + ask.0
}

enum Maybe<T> {
    Some(T),
}
impl<T> Maybe<T> {
    fn map_or<U, F: FnOnce(T) -> U>(self, _default: U, f: F) -> U {
        match self {
            Maybe::Some(x) => f(x),
        }
    }
}
struct Rule {
    by: Maybe<fn(&dyn Query, &Ask) -> u32>,
}
fn capacity(rule: Rule) -> u32 {
    let ask = Ask(12);
    let amount = |f: fn(&'static dyn Query, &Ask) -> u32| f(&Count(30), &ask);
    rule.by.map_or(0, amount)
}
fn main() {
    if capacity(Rule {
        by: Maybe::Some(total),
    }) != 42
    {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
