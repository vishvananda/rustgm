trait Pick<T> {
    fn pick(&self) -> &T;
}
impl<T> Pick<T> for T {
    fn pick(&self) -> &T {
        self
    }
}
impl<T> Pick<T> for &T {
    fn pick(&self) -> &T {
        *self
    }
}
struct Pair {
    short: [u32; 2],
    long: [u32; 3],
}
impl Pick<[u32; 2]> for Pair {
    fn pick(&self) -> &[u32; 2] {
        &self.short
    }
}
impl Pick<[u32; 3]> for Pair {
    fn pick(&self) -> &[u32; 3] {
        &self.long
    }
}
fn first<V: Pick<[u32; 3]> + Pick<[u32; 2]>>(value: &V) -> u32 {
    let picked: &[u32; 2] = value.pick();
    match picked {
        [head, ..] => *head,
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
fn main() {
    let pair = Pair {
        short: [1, 2],
        long: [3, 4, 5],
    };
    check(first(&pair) == 1);
}
