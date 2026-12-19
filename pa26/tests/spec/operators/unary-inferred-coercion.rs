// Without an annotation the local's type is still the operand's expected
// type: the block makes it `Mask`, and `!Mask` is a `Shown`.
use core::ops::Not;

struct Mask(u8);
struct Shown(u8);

impl Not for Mask {
    type Output = Shown;
    fn not(self) -> Shown {
        Shown(!self.0)
    }
}

fn main() {
    let shown = !{ Mask(3) };
    let _ = shown;
}
