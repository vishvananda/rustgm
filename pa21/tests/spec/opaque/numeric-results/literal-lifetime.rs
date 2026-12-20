trait Apply<'a, V, R> {
    fn check(self, item: &'a R) -> V;
}
impl<'a, V, R> Apply<'a, V, R> for V {
    fn check(self, _item: &'a R) -> V {
        self
    }
}
struct Input<'a>(&'a u8);
fn sample<'a>(_: &'a Input<'a>) -> impl Apply<'a, u64, Input<'a>> {
    21
}
fn main() {
    let n = 1;
    let input = Input(&n);
    let item = sample(&input).check(&input);
    let _ = 1 / ((item == 21) as u8);
}
