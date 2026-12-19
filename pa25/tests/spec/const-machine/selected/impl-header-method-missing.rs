struct Config(u8);

impl Config {
    const DATE: Self = Self(1);
    const fn encode(&self) -> u8 {
        self.0
    }
}

struct Format<const CODE: u8>;

const DATE: u8 = Config::DATE.decode();

impl Format<DATE> {
    const DATE: Self = Self;
}

fn main() {
    let _ = Config::DATE.encode();
}
