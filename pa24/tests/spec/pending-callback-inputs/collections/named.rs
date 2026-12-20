trait Supply {
    type Item;
    fn get(&self) -> Self::Item;
}
struct Given<T>(T);
struct Make<F>(F);
impl<T: Copy> Supply for Given<T> {
    type Item = T;
    fn get(&self) -> T {
        self.0
    }
}

impl<F: Fn() -> U, U> Supply for Make<F> {
    type Item = U;
    fn get(&self) -> U {
        (self.0)()
    }
}

fn supply<F: Fn() -> U, U>(f: F) -> Make<F> {
    Make(f)
}

fn read<A: Supply, B: Supply<Item = A::Item>>(x: A, y: B) -> (A::Item, A::Item) {
    (x.get(), y.get())
}

fn literal() -> &'static str {
    "hello"
}

fn pair(text: &str) -> (&str, &str) {
    read(Given(text), supply(literal))
}

fn main() {
    let _ = pair("hello");
}
