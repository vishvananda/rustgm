// An impl header can need a constant whose initializer calls an inherent
// const method, before any header of the crate is finished.
struct Format<const CODE: u16>;

const DATE: u16 = Config::DATE.encode();
impl Format<DATE> {
    const DATE: Self = Self;
    fn parts(&self) -> u8 {
        1
    }
}

const TIME: u16 = Config::TIME.encode();
impl Format<TIME> {
    const TIME: Self = Self;
    fn parts(&self) -> u8 {
        2
    }
}

trait Code<const SHIFT: u16> {
    fn code(&self) -> u16;
}

impl Code<{ Config::DATE.shifted([0; 2]) }> for Format<{ Config::encode(&Config::DATE) }> {
    fn code(&self) -> u16 {
        10
    }
}

impl Code<{ Wrapper(Config::TIME).inner() }> for Wrapper<Config> {
    fn code(&self) -> u16 {
        self.0.encode()
    }
}

type Setup = Config;

mod hack {
    use super::Config;

    impl Config {
        pub const fn encode(&self) -> u16 {
            self.kind as u16 * 100 + Self::offset()
        }
    }
}

// This impl names its type through an alias, and `shifted` needs another
// method's value for its own signature.
impl Setup {
    const fn shifted(&self, by: [u8; Config::TIME.width()]) -> u16 {
        self.encode() + by[0] as u16
    }

    const fn offset() -> u16 {
        7
    }
}

struct Wrapper<T>(T);

impl Wrapper<Config> {
    const fn inner(&self) -> u16 {
        self.0.encode()
    }
}

struct Config {
    kind: u8,
}

impl Config {
    const DATE: Self = Self { kind: 1 };
    const TIME: Self = Self { kind: 2 };

    const fn width(&self) -> usize {
        self.kind as usize
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    check(Format::<107>::DATE.parts() == 1);
    check(Format::<207>::TIME.parts() == 2);
    check(<Format<107> as Code<107>>::code(&Format::DATE) == 10);
    check(<Wrapper<Config> as Code<207>>::code(&Wrapper(Config::TIME)) == 207);
}
