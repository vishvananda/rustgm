#[probe::stamp(module)]
mod values {
    #[cfg(any())]
    pub const DELTA: u8 = inactive;
    pub const DELTA: u8 = 2;
    pub fn answer() -> u8 { 40 + DELTA }
}

mod client {
    pub fn read() -> u8 { super::values::answer() }
}

fn main() {
    println!("{}", STAMP_MODULE);
    println!("{}", client::read());
}
