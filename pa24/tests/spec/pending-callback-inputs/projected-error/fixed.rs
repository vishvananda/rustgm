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

fn convert<E>(n: u32) -> Step<u32, E> {
    Step::Yes(n + 2)
}

fn parse<'a, S: Source<'a>>(s: S) -> Step<u32, S::Error> {
    let outcome = run(s.value(), |card| convert::<u8>(card));
    outcome
}

fn main() {
    let val = match parse(Page) {
        Step::Yes(n) => n,
        Step::No(_) => 0,
    };
    let _ = 1 / ((val == 7) as i32);
}
