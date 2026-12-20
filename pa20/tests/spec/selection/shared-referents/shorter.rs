trait Select: Sized {
    fn pick(&self, other: &Self) -> Self;
}
impl Select for &u8 {
    fn pick(&self, other: &Self) -> Self {
        if **self < **other { *self } else { *other }
    }
}
fn earlier<'a, 'b: 'a>(left: &&'b u8, right: &&'a u8) -> &'a u8 {
    Select::pick(left, right)
}
fn main() {
    let x = 9;
    let y = 4;
    let _ = 1 / ((*earlier(&&x, &&y) == 4) as u8);
}
