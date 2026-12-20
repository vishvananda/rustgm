#[macro_export]
macro_rules! label {
    () => { "value=" };
}

#[macro_export]
macro_rules! describe {
    ($value:expr) => { concat!($crate::label!(), stringify!($value)) };
}

#[macro_export]
macro_rules! missing {
    () => { concat!($crate::caller_only!(), "!") };
}
