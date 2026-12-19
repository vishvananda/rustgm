// The family's declared bound does not include `Tick`. The impl for the
// definition is not visible through the rigid family application.
trait Spread {
    fn spread(self) -> u8;
}

trait Tick {
    fn tick(&mut self) -> u8;
}

trait Size {
    type ArrayType<T: Copy>: Spread;
}

fn tally<T: Copy, U: Size>(mut x: U::ArrayType<T>) -> u8 {
    x.tick()
}

struct Pair<T>([T; 2]);

impl<T: Copy> Spread for Pair<T> {
    fn spread(self) -> u8 {
        2
    }
}

impl<T: Copy> Tick for Pair<T> {
    fn tick(&mut self) -> u8 {
        1
    }
}

fn main() {}
