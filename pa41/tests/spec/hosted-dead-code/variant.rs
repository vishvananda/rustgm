#![deny(unfulfilled_lint_expectations)]

enum Action {
    Read,
    #[expect(dead_code, reason = "the writer is optional")]
    Write,
}

fn main() {
    let _ = Action::Read;
    #[cfg(reachable)]
    let _ = Action::Write;
}
