macro_rules! read_bytes {
    ($path:expr) => {
        include_bytes!($path)
    };
}

pub(crate) use read_bytes;
