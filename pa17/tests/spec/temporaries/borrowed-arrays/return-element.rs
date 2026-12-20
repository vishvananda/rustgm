struct Member<'a>(&'a mut u32);
impl<'a> Drop for Member<'a> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}
fn first<'a>(items: &'a [Member<'a>]) -> &'a Member<'a> {
    &items[0]
}
fn saved<'a>(count: &'a mut u32) -> &'a Member<'a> {
    let member = Member(count);
    first(&[member])
}
fn main() {}
