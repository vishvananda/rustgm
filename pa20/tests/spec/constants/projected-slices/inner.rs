trait Source: 'static {
    type Item;
}
trait Pack {
    type Input: Source;
    const ALL: &'static [<Self::Input as Source>::Item];
}
fn main() {}
