struct Config(u8);

impl Config {
    const DATE: Self = Self(1);
    const fn encode(&self) -> u8 {
        self.0 + 1
    }
}

struct Format<const CODE: u8>;

const DATE: u8 = Config::DATE.encode();

impl Format<DATE> {
    fn parts(&self) -> u8 {
        1
    }
}

fn main() {
    let _ = Format::<1>.parts();
}
