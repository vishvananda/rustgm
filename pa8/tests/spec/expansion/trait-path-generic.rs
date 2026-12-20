mod provider {
    pub trait Read<T> {
        fn read(&self, item: T) -> T;
    }
}
struct Source;
macro_rules! implement {
    ($bound:path) => {
        impl $bound for Source {
            fn read(&self, item: u8) -> u8 {
                item
            }
        }
        fn read<T: $bound>(item: &T) -> u8 {
            item.read(42)
        }
    };
}
implement!(provider::Read<u8>);
fn main() {
    let _ = read(&Source);
}
