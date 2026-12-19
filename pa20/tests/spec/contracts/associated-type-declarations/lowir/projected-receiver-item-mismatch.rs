// The outer member's bound carries the receiver's item, `u16`, which differs
// from the item this implementation declares.
trait Iter {
    type Item;
}

trait IntoIter {
    type Item;
    type IntoIter: Iter<Item = Self::Item>;
}

trait Size {
    type ArrayType: IntoIter<Item = u16>;
}

struct Array<U: Size>(U::ArrayType);

impl<U: Size> IntoIter for Array<U> {
    type Item = u8;
    type IntoIter = <U::ArrayType as IntoIter>::IntoIter;
}

fn main() {}
