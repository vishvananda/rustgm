struct Text(u8);
impl Text {
    fn new() -> Self {
        Self(0)
    }
    fn empty(&self) -> bool {
        self.0 == 0
    }
    fn push(&mut self, value: u8) {
        self.0 += value;
    }
}

trait Read<I, O> {
    fn run(&mut self, input: &mut I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn run(&mut self, input: &mut I) -> O {
        self(input)
    }
}
enum Mark<T> {
    No,
    Yes(T),
}
struct Repeated<F, I, O>(F, Mark<(I, O)>);
fn repeat<I, O, F: Read<I, O>>(read: F) -> Repeated<F, I, O> {
    Repeated(read, Mark::No)
}
impl<I, O, F: Read<I, O>> Repeated<F, I, O> {
    fn fold<R, Init: FnMut() -> R, Op: FnMut(R, O) -> R>(
        mut self,
        mut init: Init,
        mut op: Op,
    ) -> impl Read<I, R> {
        move |input: &mut I| op(init(), self.0.run(input))
    }
}
fn byte(input: &mut &u8) -> u8 {
    **input
}
fn main() {
    let mut src = &7u16;
    let out = repeat(byte)
        .fold(Text::new, |mut state, byte| {
            if state.empty() {
                state.push(byte);
            }
            state
        })
        .run(&mut src);
    let _ = 1 / ((out.0 == 7) as u8);
}
