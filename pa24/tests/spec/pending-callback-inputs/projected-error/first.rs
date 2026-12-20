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

fn run<T, U, F: Fn(T) -> U>(x: T, f: F) -> U {
    f(x)
}

fn convert<E>(n: u32) -> Step<E, u32> {
    Step::No(n + 2)
}

fn parse<'a, S: Source<'a>>(s: S) -> Step<S::Error, u32> {
    let outcome = run(s.value(), |card| convert(card));
    outcome
}

fn main() {
    let val = match parse(Page) {
        Step::Yes(_) => 0,
        Step::No(n) => n,
    };
    let _ = 1 / ((val == 7) as i32);
}
