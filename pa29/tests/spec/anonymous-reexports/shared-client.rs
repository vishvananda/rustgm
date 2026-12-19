mod named {
    use narrow::*;

    pub fn shorten(n: u32) -> u8 {
        n.shorten()
    }
}

mod unnamed {
    use narrow::prelude::*;

    pub fn widen(n: u8) -> u64 {
        n.widen()
    }
}

mod nested {
    use narrow::nested::*;

    pub fn truncate(n: u32) -> u8 {
        n.truncate()
    }
}

fn main() {
    if named::shorten(300) != 44 || unnamed::widen(255) != 255 || nested::truncate(256) != 0 {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}
