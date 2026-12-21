use core::ops::Add;
struct Wrap<T>(T);
impl<T> Add for Wrap<T> {
    type Output = T;
    fn add(self, _: Self) -> T { self.0 }
}
fn first<'a>(s: &'a str) -> &'a str { Wrap("suffix") + Wrap(s) }
fn main() { let _text = first("hello"); }
