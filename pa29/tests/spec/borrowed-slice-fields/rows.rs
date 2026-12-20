extern crate markers;
use markers::{Mark, Row};

pub const ROWS: &[Row<'_>] = &[
    Row {
        marks: &[Mark::Digit(&4), Mark::Gap],
        label: "left",
    },
    Row {
        marks: &[Mark::Gap, Mark::Digit(&8), Mark::Digit(&1)],
        label: "right",
    },
];

pub fn saved() -> &'static [Row<'static>] {
    const SMALL: &[Row<'_>] = &[Row {
        marks: &[Mark::Digit(&7)],
        label: "bottom",
    }];
    SMALL
}
