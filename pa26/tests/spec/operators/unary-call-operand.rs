// A call operand of `-` gets no type from the expectation: its type is
// still unknown when the operator is selected.
use core::ops::Neg;

struct Level(i32);

impl Neg for Level {
    type Output = Level;
    fn neg(self) -> Level {
        Level(-self.0)
    }
}

trait Make {
    fn make() -> Self;
}

impl Make for Level {
    fn make() -> Level {
        Level(3)
    }
}

fn make<N: Make>() -> N {
    N::make()
}

fn main() {
    let level: Level = -make();
    let _ = level.0;
}
