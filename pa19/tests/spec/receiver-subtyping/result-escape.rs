struct R<'a>(&'a u8);
impl<'a> R<'a> {
    fn get(self) -> &'a u8 {
        self.0
    }
}
// A fresh impl lifetime may be shorter than the receiver's, never longer.
fn longer<'s, 'l>(r: R<'s>) -> &'l u8 {
    r.get()
}
fn main() {}
