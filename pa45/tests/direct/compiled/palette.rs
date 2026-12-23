use std::cell::Cell;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Color {
    Blue,
    Green,
}

impl Color {
    pub const ALL: [Self; 2] = [Self::Blue, Self::Green];
    pub const COUNTS: [Cell<u8>; 2] = [Cell::new(0), Cell::new(0)];
}
