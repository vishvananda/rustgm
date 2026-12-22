trait Byte {
    fn byte(self) -> u8;
}

struct Packet<T>(T);

impl Byte for Packet<u8> {
    fn byte(self) -> u8 {
        self.0
    }
}

fn packet(first: bool) -> impl Byte {
    if first {
        return Packet(7);
    }
    Packet(3)
}

fn main() {
    let _ = 1 / ((packet(true).byte() + packet(false).byte() == 10) as u8);
}
