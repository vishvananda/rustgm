fn with<'a, O, P: FnMut(&mut &'a u8) -> O, F: FnOnce() -> P>(mut input: &'a u8, make: F) -> O {
    make()(&mut input)
}
enum Choice<T, E> {
    Yes(T),
    No(E),
}
fn read<'a>(value: &'a u8) -> Choice<&'static u8, u8> {
    with(value, || move |input: &mut &'a u8| Choice::Yes(*input))
}
fn main() {
    let x = 9;
    let out = match read(&x) {
        Choice::Yes(n) => *n,
        _ => 0,
    };
    let _ = 1 / ((out == 9) as u8);
}
