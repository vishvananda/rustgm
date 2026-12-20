trait Read<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> O;
    fn apply<R, G: FnMut(O) -> R>(mut self, mut g: G, i: &mut I) -> R {
        g(self.read(i))
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}

struct Word(u8);
impl Word {
    fn val(&'static self) -> u8 {
        self.0
    }
}
fn first<'a>(i: &mut &'a Word) -> &'a Word {
    *i
}
fn parse(i: &mut &Word) -> u8 {
    first.apply(|x| x.val(), i)
}
fn main() {
    let w = Word(7);
    let _ = 1 / ((parse(&mut &w) == 7) as u8);
}
