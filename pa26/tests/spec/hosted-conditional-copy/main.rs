struct Byte<'a>(&'a u8);
impl Copy for Byte<'static> {}
impl Clone for Byte<'static> {
    fn clone(&self) -> Self {
        *self
    }
}

fn read(value: Byte<'_>) -> u8 {
    *value.0
}

fn inspect<'a>(value: Byte<'a>) -> u8 {
    let Byte(reference) = value;
    let _ = value;
    *reference + *value.0
}

#[cfg(short)]
fn forward<'a>(value: Option<Byte<'a>>) -> Option<Byte<'a>> {
    value
}

static DATA: u8 = 11;

fn main() {
    let byte = Byte(&DATA);
    let other = 4;
    println!("{} {}", read(byte) + read(byte), inspect(Byte(&other)));
}
