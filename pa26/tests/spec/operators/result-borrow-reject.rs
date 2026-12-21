use core::ops::Add;
struct Wrap<T>(T);
impl<T> Add for Wrap<T> {
    type Output = T;
    fn add(self, _: Self) -> T { self.0 }
}
fn first<'a>(s: &'a str) -> &'static str { Wrap(s) + Wrap("suffix") }
fn main() { let _text = first("hello"); }
