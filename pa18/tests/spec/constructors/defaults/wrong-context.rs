enum Value<A, B = u8> {
    First(A),
    Second(B),
    Flag(bool),
}

fn score(_: Value<u16, bool>) -> u8 {
    42
}

fn main() {
    let n = score(Value::<u16>::Flag(true));
    let _ = 1 / ((n == 42) as u8);
}
