mod first {
    use one::*;

    pub fn read() -> u32 {
        NUMBER
    }
}

mod second {
    use one::*;

    pub fn read() -> u32 {
        value(make())
    }
}

fn main() {
    let _ = first::read() + second::read() + first::DATA;
}
