fn with<'a, O, P: FnMut(&mut &'a u8) -> O, F: FnOnce() -> P>(mut input: &'a u8, make: F) -> O {
    make()(&mut input)
}
enum Choice<T, E> {
    Yes(T),
    No(E),
}
fn read<'a, 'b>(value: &'a u8, other: &'b u8) -> Choice<(&'a u8, &'a u8), u8> {
    with(value, || {
        move |input: &mut &'a u8| Choice::Yes((*input, other))
    })
}
fn main() {
    let x = 9;
    let y = 4;
    let out = match read(&x, &y) {
        Choice::Yes((a, b)) => *a - *b,
        _ => 0,
    };
    let _ = 1 / ((out == 5) as u8);
}
