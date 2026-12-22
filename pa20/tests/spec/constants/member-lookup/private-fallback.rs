mod packet {
    pub struct Tag;
    impl Tag {
        const WIDTH: u8 = 3;
        pub fn local() -> u8 { Self::WIDTH }
    }
}

trait Layout {
    const WIDTH: u8 = 9;
}

impl Layout for packet::Tag {}

fn main() {
    let _ = 1 / ((packet::Tag::WIDTH == 9 && packet::Tag::local() == 3) as u8);
}
