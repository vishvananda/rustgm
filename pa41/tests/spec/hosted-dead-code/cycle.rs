#![deny(unfulfilled_lint_expectations)]
#![expect(dead_code, reason = "these operations are reserved for a future caller")]

fn forward(n: u32) -> u32 {
    if n == 0 { 1 } else { backward(n - 1) }
}

fn backward(n: u32) -> u32 {
    forward(n)
}

fn main() {
    #[cfg(reachable)]
    {
        let call: fn(u32) -> u32 = forward;
        assert_eq!(call(4), 1);
    }
}
