trait Read {
    type Element;
    fn read(&self) -> Self::Element;
}
struct Number(u32);
impl Read for Number {
    type Element = u32;
    fn read(&self) -> u32 {
        self.0
    }
}
struct Frame<T: ?Sized>(u8, T);

fn view(frame: &Frame<Number>) -> &Frame<dyn Read<Element = u32>> {
    frame as &Frame<dyn Read<Element = _>>
}

fn main() {
    let frame = Frame(3, Number(19));
    let wide = view(&frame);
    let _ = 1 / ((wide.0 == 3 && wide.1.read() == 19) as u8);
}
