#![deny(dead_code, unfulfilled_lint_expectations)]

macro_rules! item { () => { fn generated() {} } }

const fn check() {}

fn _unused() {
    item!();
    let _closure = || { fn local() {} };
    const _: () = { check() };
    #[cfg(expect_inner)]
    #[expect(dead_code)]
    fn inner() {}
}

#[allow(dead_code)]
fn helper() {
    #[deny(dead_code)]
    fn unreachable() {}
}

struct Worker;
impl Worker {
    fn _start() { fn nested() {} }
}

fn main() {
    let _ = Worker;
    #[cfg(reachable)]
    _unused();
}
