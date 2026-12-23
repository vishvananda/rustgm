struct Packet<T: Copy>(T);
struct Outer(Packet<&'static u8>);

fn main() {
    let outer = Outer(Packet(&19));
    let _ = 1 / ((*outer.0.0 == 19) as u8);
}
