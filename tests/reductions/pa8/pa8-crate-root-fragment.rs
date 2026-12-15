struct Record;
macro_rules! accept {
    ($ty:ty, $path:path) => {
        fn value() -> $ty { $path }
    };
}
macro_rules! forward {
    () => { accept!($crate::Record, $crate::Record); };
}
forward!();
fn main() { let _ = value(); }
