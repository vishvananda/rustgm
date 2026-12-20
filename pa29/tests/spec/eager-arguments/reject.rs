#[macro_export]
macro_rules! caller_only {
    () => { "caller" };
}

fn main() {
    let _: &'static str = package::missing!();
}
