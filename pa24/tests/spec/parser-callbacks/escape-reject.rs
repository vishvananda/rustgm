trait Read<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
    fn map<R, G: FnMut(O) -> R>(self, g: G) -> Map<Self, G, I, O, R> {
        Map(self, g, Never::Empty)
    }
}
enum Never<T> {
    Empty,
    Used(T),
}
struct Map<F, G, I, O, R>(F, G, Never<(I, O, R)>);
impl<I, O, F: Read<I, O>, R, G: FnMut(O) -> R> Read<I, R> for Map<F, G, I, O, R> {
    fn read(&mut self, i: &mut I) -> R {
        (self.1)(self.0.read(i))
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}

struct Word(u8);
impl Word {
    fn val(&self) -> u8 {
        self.0
    }
}
fn first<'a>(i: &mut &'a Word) -> &'a Word {
    *i
}
fn parse<'a>(i: &mut &'a Word) -> &'static Word {
    first
        .map(|x| {
            let _ = x.val();
            x
        })
        .read(i)
}
fn main() {
    let w = Word(7);
    let _ = 1 / ((parse(&mut &w).val() == 7) as u8);
}
