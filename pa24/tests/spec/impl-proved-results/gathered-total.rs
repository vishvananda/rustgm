// The closure's result names the walked slice's lifetime only through the
// impl that `gather` selects for `Total<&u8>`.
struct Wrap<T>(T);

impl<T> Wrap<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Wrap<U> {
        Wrap(f(self.0))
    }
}

trait Gather<T> {
    fn gather(last: T, sum: u32) -> Self;
}

struct Walk<'a>(&'a [u8]);

impl<'a> Walk<'a> {
    fn gather<B: Gather<&'a u8>>(&self) -> B {
        let rest: &'a [u8] = self.0;
        let sum = rest[0] as u32 + rest[1] as u32 + rest[2] as u32;
        B::gather(&rest[2], sum)
    }
}

struct Total<T> {
    sum: u32,
    last: T,
}

impl<'a> Gather<&'a u8> for Total<&'a u8> {
    fn gather(last: &'a u8, sum: u32) -> Self {
        Total { sum, last }
    }
}

fn sum(xs: &[u8]) -> (u32, u8) {
    let total = Wrap(Walk(xs)).map(|w| w.gather::<Total<&u8>>()).0;
    (total.sum, *total.last)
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
    let (total, last) = sum(&[1, 2, 3]);
    check(total == 6 && last == 3);
}
