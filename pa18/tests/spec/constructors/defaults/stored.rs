enum Value<A, B = u8> {
    First(A),
    Second(B),
    Flag(bool),
}

fn score<A, B>(_: Value<A, B>) -> u8 {
    42
}

fn main() {
    let f = Value::<u16>::Flag;
    let n = score(f(true));
    let _ = 1 / ((n == 42) as u8);
}
