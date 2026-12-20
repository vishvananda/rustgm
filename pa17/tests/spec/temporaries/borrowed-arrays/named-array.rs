struct Member<'a>(&'a mut u32);
impl<'a> Drop for Member<'a> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}
fn read<'a>(items: &'a [Member<'a>]) -> u32 {
    *items[0].0
}
fn main() {
    let mut count = 3;
    let member = Member(&mut count);
    let n = {
        let items = [member];
        read(&items)
    };
    let _ = 1u32 / ((n == 3 && count == 4) as u32);
}
