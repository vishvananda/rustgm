#![deny(unfulfilled_lint_expectations)]
#![expect(ellipsis_inclusive_range_patterns)]

pub fn selected(value: u8) -> bool {
    match value {
        1..=4 => true,
        _ => false,
    }
}
