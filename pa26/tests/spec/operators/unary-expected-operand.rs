// The operand of `-` and `!` takes the expectation of the whole
// expression. A block, `if`, `match` or `loop` operand coerces its result
// to it, so the generic call inside gets its type before the operator is
// selected.
use core::ops::{Neg, Not};

#[derive(Clone, Copy)]
struct Level(i32);

impl Neg for Level {
    type Output = Level;
    fn neg(self) -> Level {
        Level(-self.0)
    }
}

#[derive(Clone, Copy)]
struct Mask(u8);

impl Not for Mask {
    type Output = Mask;
    fn not(self) -> Mask {
        Mask(!self.0)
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

impl Make for Mask {
    fn make() -> Mask {
        Mask(15)
    }
}

fn make<N: Make>() -> N {
    N::make()
}

fn main() {
    let mut level = Level(1);
    if level.0 > 0 {
        level = -{ make() };
    }
    let matched: Level = -match level.0 {
        0 => make(),
        _ => make(),
    };
    let looped: Level = -loop {
        break make();
    };
    let mask: Mask = !if level.0 < 0 { make() } else { make() };
    let _ = (level.0, matched.0, looped.0, mask.0);
}
