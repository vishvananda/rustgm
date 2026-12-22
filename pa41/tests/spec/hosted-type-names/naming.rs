#![deny(unfulfilled_lint_expectations)]

#[cfg(not(clean))]
#[expect(non_camel_case_types, reason = "the public spelling is fixed")]
pub type byte_count = u8;

#[cfg(clean)]
#[expect(non_camel_case_types, reason = "the public spelling is fixed")]
pub type ByteCount = u8;

fn main() {}
