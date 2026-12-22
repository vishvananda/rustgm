struct Held<'a: 'static>(&'a u8);

fn read<'a: 'static>(value: &'a u8) -> u8 {
    let reader = |input: Held<'a>| *input.0;
    reader(Held(value))
}

fn main() {
    let _ = 1 / ((read(&42) == 42) as u8);
}
