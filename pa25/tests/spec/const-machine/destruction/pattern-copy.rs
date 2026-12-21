struct Envelope<T>(T);

const fn open<T: Copy>(Envelope(value): Envelope<T>) -> T {
    value
}

const CODE: u8 = open(Envelope(8u8));

fn main() {
    let _ = 1 / ((CODE == 8) as u8);
}
