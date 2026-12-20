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
fn value(key: u8, input: &u8) -> u8 {
    let local = 41u8;
    let selected = match key {
        0 => Pick::Present(input),
        1 => Pick::Present(&local),
        _ => Pick::Absent,
    };
    read(selected)
}
fn main() {
    let value_arg = 42u8;
    let _ = 1 / ((value(0, &value_arg) == 42u8) as u8);
    let _ = 1 / ((value(1, &value_arg) == 41u8) as u8);
}
