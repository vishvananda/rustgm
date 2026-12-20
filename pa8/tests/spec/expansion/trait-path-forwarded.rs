mod provider {
    pub trait Read<T> {
        fn read(&self, item: T) -> T;
    }
}
struct Source;
macro_rules! invoke {
    ($path:path, $item:expr) => {
        <Source as $path>::read($item, 42)
    };
}
macro_rules! implement {
    ($bound:path) => {
        impl $bound for Source {
            fn read(&self, item: u8) -> u8 {
                item
            }
        }
        fn read(item: &Source) -> u8 {
            invoke!($bound, item)
        }
    };
}
implement!(provider::Read<u8>);
fn main() {
    let _ = read(&Source);
}
