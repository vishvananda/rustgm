struct Packet<T: Copy>(T);
struct Mark;
const EMPTY: Option<Packet<Mark>> = None;

fn main() {}
