use core::ops::Deref;
struct View<'a>([&'a u8; 1]);
impl<'a> Deref for View<'a> {
    type Target = [&'a u8];
    fn deref(&self) -> &Self::Target { &self.0 }
}
fn first<'a>(view: &View<'a>) -> &'static u8 { view[0] }
fn main() {}
