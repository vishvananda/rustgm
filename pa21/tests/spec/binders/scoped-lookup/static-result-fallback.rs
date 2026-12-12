trait Get<'a> {
    fn read(x: &'a u8) -> &'static u8;
}
struct Always;
impl<'a> Get<'a> for Always {
    fn read(_: &'a u8) -> &'static u8 {
        &7
    }
}
struct Tied;
impl Get<'static> for Tied {
    fn read(x: &'static u8) -> &'static u8 {
        x
    }
}
struct S<F>(F);
impl<F: for<'a> Get<'a>> S<F> {
    fn get(&mut self) -> u8 {
        7
    }
}
trait Mention {
    fn get(&mut self) -> u16;
}
impl Mention for S<Tied> {
    fn get(&mut self) -> u16 {
        9
    }
}
fn main() {
    let mut s = S(Tied);
    let _: u16 = s.get();
}
