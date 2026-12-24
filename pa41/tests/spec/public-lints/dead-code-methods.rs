#![deny(dead_code)]

pub struct Handle(u8);

impl Handle {
    fn new(v: u8) -> Self {
        Self(v)
    }

    fn read(&self) -> u8 {
        self.0
    }
}

pub fn run() -> u8 {
    let h = Handle::new(42);
    h.read()
}
