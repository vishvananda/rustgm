enum Value<A, B = A> {
    First(A),
    Second(B),
    Flag(bool),
}

fn score<A, B>(_: Value<A, B>) -> u8 {
    42
}

fn main() {
    let n = score(Value::<u16>::Second(7u16));
    let _ = 1 / ((n == 42) as u8);
}
