#![deny(unfulfilled_lint_expectations)]

#[expect(rust_2018_compatibility)]
pub trait Shape {
    fn measure(&self, u8);
}

#[expect(bare_trait_objects)]
pub fn inspect(_: &Shape) {}

#[expect(ellipsis_inclusive_range_patterns)]
pub fn selected(value: u8) -> bool {
    match value {
        1...4 => true,
        _ => false,
    }
}
