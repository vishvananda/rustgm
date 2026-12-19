// Without a bound on the receiver, its parent application is unproven and
// supplies no declared bounds of the outer member.
trait Iter {
    type Item;
}

trait IntoIter {
    type Item;
    type IntoIter: Iter<Item = Self::Item>;
}

trait Size {
    type ArrayType;
}

struct Array<U: Size>(U::ArrayType);

impl<U: Size> IntoIter for Array<U> {
    type Item = u8;
    type IntoIter = <U::ArrayType as IntoIter>::IntoIter;
}

fn main() {}
