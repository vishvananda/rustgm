#[macro_export]
macro_rules! refuse {
    () => { compile_error!("unavailable here") };
}

#[macro_export]
macro_rules! dispatch {
    () => { missing!() };
}

#[macro_export]
macro_rules! forward {
    ($expression:expr) => { $expression };
}
