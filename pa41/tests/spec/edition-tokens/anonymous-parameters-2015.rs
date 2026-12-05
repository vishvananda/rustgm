trait Takes {
    fn first(&self, u8) -> u8;
    fn second<'a>(&'a self, &'a u8, (u8, u8)) -> u8;
    fn defaulted(u8) -> u8 { 42 }
}

struct Receiver;

impl Takes for Receiver {
    fn first(&self, value: u8) -> u8 { value }
    fn second<'a>(&'a self, value: &'a u8, pair: (u8, u8)) -> u8 {
        *value + pair.0 + pair.1
    }
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    if Receiver.first(42) != 42
        || Receiver.second(&21, (10, 11)) != 42
        || Receiver::defaulted(0) != 42
    {
        unsafe { abort() }
    }
}
