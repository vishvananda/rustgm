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
fn main() {
    let mut s = S(Always);
    let _: u8 = s.get();
}
