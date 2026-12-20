trait Leaf: 'static {}
trait Stem: Leaf {}
trait Source {
    type Item: Stem;
}
trait Pack {
    type Input: Source;
    const ALL: &'static [<Self::Input as Source>::Item];
}
fn main() {}
