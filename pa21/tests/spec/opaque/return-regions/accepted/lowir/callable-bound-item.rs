trait Probe {
    fn test(self, x: &u8) -> bool;
}
struct Yes;
impl Probe for Yes {
    fn test(self, _: &u8) -> bool {
        true
    }
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Get {
    type Item;
    fn get(&self) -> Self::Item;
}
struct Pair {
    v: [u8; 2],
}
struct First<'a>(&'a [u8; 2]);
impl<'a> Get for First<'a> {
    type Item = &'a u8;
    fn get(&self) -> &'a u8 {
        &self.0[0]
    }
}
fn pick<F: Probe>(v: &[u8; 2], f: F) -> impl Get<Item = &u8> {
    let _ = f.test(&v[0]);
    First(v)
}
fn main() {
    let p = Pair { v: [5, 6] };
    check(*pick(&p.v, Yes).get() == 5);
}
