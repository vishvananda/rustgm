trait Replace {
    fn replace(&mut self, other: &Self);
}
impl Replace for &u8 {
    fn replace(&mut self, other: &Self) {
        *self = *other;
    }
}
fn store<'a, 'b>(left: &mut &'a u8, right: &&'b u8) {
    Replace::replace(left, right);
}
fn main() {}
