enum Pick<T> {
    Present(T),
    Absent,
}
fn read(selected: Pick<&u8>) -> u8 {
    match selected {
        Pick::Present(value) => *value,
        Pick::Absent => 0,
    }
}
fn value(key: u8, input: &u8) -> Pick<&u8> {
    let local = 41u8;
    let selected = match key {
        0 => Pick::Present(input),
        1 => Pick::Present(&local),
        _ => Pick::Absent,
    };
    selected
}
fn main() {}
