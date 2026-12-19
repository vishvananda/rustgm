extern crate registry;

fn increment(input: u8) -> u8 {
    input + 1
}

const STEP: registry::Entry = registry::register(&(increment as registry::Callback));

fn main() {
    if STEP.rule.run(41) != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
