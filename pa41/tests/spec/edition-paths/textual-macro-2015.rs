// A macro without `#[macro_export]` is only in textual scope, so the
// crate root's path scope does not hold it.
macro_rules! seven {
    () => {
        7u8
    };
}

fn main() {
    let _ = ::seven!();
}
