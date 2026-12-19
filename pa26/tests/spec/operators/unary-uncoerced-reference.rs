// Only a block, `if`, `match` or `loop` operand coerces to the expected
// type. A borrow, a parenthesized borrow and a call operand keep their own
// type, and an operand of a field access has no expected type.
use core::ops::{Neg, Not};

struct Level(i32);

impl Neg for &Level {
    type Output = Level;
    fn neg(self) -> Level {
        Level(-self.0)
    }
}

struct Mask(u8);
struct Shown(u8);

impl Not for Mask {
    type Output = Shown;
    fn not(self) -> Shown {
        Shown(!self.0)
    }
}

fn borrowed(level: &Level) -> &Level {
    level
}

fn main() {
    let level = Level(4);
    let direct: Level = -&level;
    let grouped: Level = -(&level);
    let called: Level = -borrowed(&level);
    let field = (-{ &level }).0;
    let shown: Shown = !Mask(3);
    let inferred = !Mask(5);
    let _ = (direct.0, grouped.0, called.0, field, shown.0, inferred.0);
}
