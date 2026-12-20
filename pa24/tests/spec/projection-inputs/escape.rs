trait Raw {
    type Elem;
}
struct Borrow<T>(T);
impl<T> Raw for Borrow<&mut T> {
    type Elem = T;
}
enum Spare<T> {
    Empty,
    Full(T),
}
struct Row<S: Raw<Elem = A>, A = <S as Raw>::Elem> {
    data: S,
    spare: Spare<A>,
}
type View<'a, T> = Row<Borrow<&'a mut T>>;
fn visit<T, F: FnOnce(View<T>)>(input: &mut T, f: F) {
    f(Row {
        data: Borrow(input),
        spare: Spare::Empty,
    });
}
fn replace<T: 'static>(input: &mut T, value: T) {
    visit(input, |view| {
        let _: &'static mut T = view.data.0;
    });
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let old = 7u32;
    let next = 42u32;
    let mut obj = &old;
    let mut z = 1;
    replace(&mut z, 42);
    if *obj != 42 {
        let _ = fail(0);
    }
}
