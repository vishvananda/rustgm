pub trait Rule {
    fn run(&self, input: u8) -> u8;
}

pub type Callback = fn(u8) -> u8;

impl Rule for Callback {
    fn run(&self, input: u8) -> u8 {
        self(input)
    }
}

pub struct Entry {
    pub rule: &'static dyn Rule,
}

pub const fn register(f: &'static Callback) -> Entry {
    Entry { rule: f }
}
