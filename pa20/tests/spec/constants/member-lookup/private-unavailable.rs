mod packet {
    pub struct Tag;
    impl Tag { const WIDTH: u8 = 3; }
}

trait Layout { const WIDTH: u8 = 9; }
impl Layout for u8 {}

fn main() {
    let _ = packet::Tag::WIDTH;
}
