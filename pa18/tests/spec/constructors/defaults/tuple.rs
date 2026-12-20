struct Pair<A, B = A>(A, B);

fn main() {
    let pair = Pair::<u16>(2, 3);
    let _ = 1 / ((pair.0 + pair.1 == 5) as u8);
}
