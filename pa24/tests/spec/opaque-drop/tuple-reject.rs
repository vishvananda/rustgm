fn read<'a>(value: &'a u8) -> impl Fn() -> u8 + 'a {
    move || *value
}

fn main() {
    let mut value = 3;
    let pair = (read(&value), 1u8);
    value += pair.1;
    let _ = value;
}
