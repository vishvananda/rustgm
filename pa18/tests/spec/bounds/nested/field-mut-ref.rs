struct Packet<T: Copy>(T);
struct Outer(Packet<&'static mut u8>);

fn main() {}
