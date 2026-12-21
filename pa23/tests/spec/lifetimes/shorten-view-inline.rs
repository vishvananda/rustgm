struct View<'a>(&'a u8);
trait Read<'a> { fn get(&self) -> &'a u8; }
impl<'a> Read<'a> for View<'a> { fn get(&self) -> &'a u8 { self.0 } }
fn shorten<'a, 'b>(v: &'b View<'a>) -> &'b dyn Read<'b> { v }
fn main() { let n = 9; let v = View(&n); let obj = shorten(&v); let _check = 1 / (*obj.get() == 9) as u8; }
