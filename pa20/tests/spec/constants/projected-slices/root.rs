trait Source {
    type Item;
}
trait Pack: 'static {
    type Input: Source;
    const ALL: &'static [<Self::Input as Source>::Item];
}
fn main() {}
