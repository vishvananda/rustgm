#![allow(ellipsis_inclusive_range_patterns)]

#[cfg(any())]
pub fn disabled(value: u8) -> bool {
    match value {
        1...4 => true,
        _ => false,
    }
}

pub fn selected(value: u8) -> bool {
    match value {
        1..=4 => true,
        _ => false,
    }
}
