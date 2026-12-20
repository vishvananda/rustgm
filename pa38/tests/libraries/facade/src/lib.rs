pub use introspect as tools;

#[macro_export]
macro_rules! triple {
    ($value:expr) => {
        $crate::tools::triple!($value)
    };
}
