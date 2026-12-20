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
fn visit<T, F: for<'b> FnOnce(View<'b, T>)>(input: &mut T, f: F) {
    f(Row {
        data: Borrow(input),
        spare: Spare::Empty,
    });
}
fn replace<T>(input: &mut T, value: T) {
    visit(input, |view| {
        *view.data.0 = value;
    });
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let old = 7u32;
    let next = 42u32;
    let mut obj = &old;
    replace(&mut obj, &next);
    if *obj != 42 {
        let _ = fail(0);
    }
}
