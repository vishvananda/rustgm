use palette::Color;
use std::cell::Cell;

pub fn counts() -> &'static [Cell<u8>; 2] {
    &Color::COUNTS
}
