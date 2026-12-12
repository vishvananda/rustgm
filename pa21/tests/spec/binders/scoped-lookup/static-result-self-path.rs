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
    fn last() -> u8 {
        7
    }
    fn get(&mut self) -> u8 {
        Self::last()
    }
}
fn main() {
    let mut s = S(Always);
    let _: u8 = s.get();
}
