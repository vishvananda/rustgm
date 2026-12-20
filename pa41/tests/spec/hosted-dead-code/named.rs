#![deny(unfulfilled_lint_expectations)]

#[expect(dead_code)]
fn standby() -> u32 {
    9
}

#[expect(dead_code)]
fn backup() -> u32 {
    4
}

fn main() {
    #[cfg(reachable)]
    assert_eq!(backup(), 4);
}
