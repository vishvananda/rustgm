// The receiver's bound proves only its parent application. The outer member
// declares no bound here, so the definition cannot satisfy `Iter`.
trait Iter {
    type Item;
}

trait Source {
    type IntoIter;
}

trait IntoIter {
    type IntoIter: Iter;
}

trait Size {
    type ArrayType: Source;
}

struct Array<U: Size>(U::ArrayType);

impl<U: Size> IntoIter for Array<U> {
    type IntoIter = <U::ArrayType as Source>::IntoIter;
}

fn main() {}
