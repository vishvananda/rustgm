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
fn total(query: &'static dyn Query, ask: &Ask) -> u32 {
    query.read() + ask.0
}

fn main() {
    let f: fn(&dyn Query, &Ask) -> u32 = total;
    let ask = Ask(12);
    let count = Count(30);
    if f(&count, &ask) != 42 {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
