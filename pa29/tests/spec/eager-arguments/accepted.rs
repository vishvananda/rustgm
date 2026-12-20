// Only the provider defines a helper that expands to a literal.
#[macro_export]
macro_rules! label {
    () => { () };
}

fn main() {
    let _: &'static str = package::describe!(42);
}
