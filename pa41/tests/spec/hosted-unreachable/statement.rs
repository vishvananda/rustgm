#![deny(unfulfilled_lint_expectations)]

fn main() {
    #[cfg(not(reachable))]
    return;
    #[expect(unreachable_code)]
    let _value = 17;
}
