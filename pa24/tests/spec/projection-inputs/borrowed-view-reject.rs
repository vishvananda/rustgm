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
fn borrow<'a>(input: &mut &'a u32) {
    visit(input, |view| {
        let _: &'a mut &'a u32 = view.data.0;
    });
}
fn main() {
    let n = 7;
    let mut value = &n;
    borrow(&mut value);
}
