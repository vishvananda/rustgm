mod first {
    use self::make as build;
    use one::*;

    pub fn read() -> u32 {
        let item: Handle = build();
        item.value + DATA + NUMBER
    }
}

mod second {
    use one::*;
    use two::make;
    const NUMBER: u32 = 1;

    pub fn read() -> u32 {
        make().value + DATA + NUMBER
    }
}

mod third {
    use one::*;

    pub fn read() -> u32 {
        value(make())
    }
}

fn main() {
    if first::read() != 21 || second::read() != 17 || third::read() != 7 {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}
