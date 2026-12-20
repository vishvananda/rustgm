trait View {
    fn value(&self) -> u8;
}
impl View for u8 {
    fn value(&self) -> u8 {
        *self
    }
}
impl View for &u8 {
    fn value(&self) -> u8 {
        **self
    }
}
fn owned(n: u8) -> Result<Box<dyn View>, ()> {
    Ok(Box::new(n))
}
fn borrowed(n: &u8) -> Box<dyn View + '_> {
    Box::new(n)
}
fn main() {
    let make = || {
        #[cfg(elided)]
        let build: fn(u8) -> Result<Box<dyn View + '_>, ()> = owned;
        #[cfg(not(elided))]
        let build: fn(u8) -> Result<Box<dyn View>, ()> = owned;
        build(7)
    };
    #[cfg(escape)]
    let borrow: fn(&u8) -> Box<dyn View> = borrowed;
    #[cfg(not(escape))]
    let borrow: fn(&u8) -> Box<dyn View + '_> = borrowed;
    println!("{} {}", make().unwrap().value(), borrow(&8).value());
}
