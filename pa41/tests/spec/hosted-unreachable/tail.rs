#![deny(unfulfilled_lint_expectations)]

fn value() -> u8 {
    'result: {
        #[cfg(not(reachable))]
        break 'result 7;
        #[expect(unreachable_code)]
        31
    }
}

fn main() {
    assert_eq!(value(), 7);
}
