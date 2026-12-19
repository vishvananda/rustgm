// Method lookup on a family application finds trait methods through the
// family's declared bound, by value and by reference. It does the same on
// an associated type of that application, whose bound applies once the
// family's bound proves its parent.
trait Spread {
    fn spread(self) -> u8;
    fn peek(&self) -> u8;
}

trait Tick {
    fn tick(&mut self) -> u8;
}

trait Source {
    type Counter: Tick;
    fn counter(self) -> Self::Counter;
}

trait Size {
    type ArrayType<T: Copy>: Spread;
    type Store<T: Copy>: Source;
    fn fill<T: Copy>(value: T) -> Self::ArrayType<T>;
    fn store<T: Copy>(value: T) -> Self::Store<T>;
}

fn both<T: Copy, U: Size>(x: U::ArrayType<T>) -> u8 {
    x.peek() + x.spread()
}

fn tally<T: Copy, U: Size>(x: U::Store<T>) -> u8 {
    let mut counter = x.counter();
    counter.tick() + counter.tick()
}

struct Pair<T>([T; 2]);

impl<T: Copy> Spread for Pair<T> {
    fn spread(self) -> u8 {
        2
    }
    fn peek(&self) -> u8 {
        3
    }
}

struct Ticks(u8);

impl Tick for Ticks {
    fn tick(&mut self) -> u8 {
        self.0 += 1;
        self.0
    }
}

impl<T: Copy> Source for Pair<T> {
    type Counter = Ticks;
    fn counter(self) -> Ticks {
        Ticks(4)
    }
}

struct Two;

impl Size for Two {
    type ArrayType<T: Copy> = Pair<T>;
    type Store<T: Copy> = Pair<T>;
    fn fill<T: Copy>(value: T) -> Pair<T> {
        Pair([value, value])
    }
    fn store<T: Copy>(value: T) -> Pair<T> {
        Pair([value, value])
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    check(both::<u8, Two>(Two::fill(7u8)) == 5);
    check(tally::<u8, Two>(Two::store(7u8)) == 11);
}
