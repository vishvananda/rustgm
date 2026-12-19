// The block operand of `-` coerces its result to the expected `Level`.
// `&Level` does not coerce to `Level`, even though `-&Level` is a `Level`.
use core::ops::Neg;

struct Level(i32);

impl Neg for &Level {
    type Output = Level;
    fn neg(self) -> Level {
        Level(-self.0)
    }
}

fn main() {
    let level = Level(4);
    let negated: Level = -{ &level };
    let _ = negated.0;
}
