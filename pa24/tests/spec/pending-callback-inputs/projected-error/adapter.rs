enum Step<T, E> {
    Yes(T),
    No(E),
}

trait Source<'a> {
    type Error;
    fn value(self) -> u32;
}

struct Page;

impl<'a> Source<'a> for Page {
    type Error = u8;
    fn value(self) -> u32 {
        5
    }
}

struct Row<T>(T);

struct Mapped<T, F>(T, F);

trait Items {
    type Item;
    fn one(self) -> Self::Item;
}

impl<T, F, U> Items for Mapped<T, F>
where
    F: FnMut(T) -> U,
{
    type Item = U;
    fn one(mut self) -> U {
        (self.1)(self.0)
    }
}

impl<T> Row<T> {
    fn map<F: FnMut(T) -> U, U>(self, f: F) -> Mapped<T, F> {
        Mapped(self.0, f)
    }
}

fn take<T: Items<Item = U>, U>(items: T) -> U {
    items.one()
}

fn convert<E>(n: u32) -> Step<u32, E> {
    Step::Yes(n + 2)
}

fn parse<'a, S: Source<'a>>(s: S) -> Step<u32, S::Error> {
    let mapped = Row(s.value()).map(|card| convert(card));
    let outcome = take(mapped);
    outcome
}

fn main() {
    let val = match parse(Page) {
        Step::Yes(n) => n,
        Step::No(_) => 0,
    };
    let _ = 1 / ((val == 7) as i32);
}
