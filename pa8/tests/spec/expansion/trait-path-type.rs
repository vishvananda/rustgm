mod provider {
    pub trait Read<T> {
        fn read(&self, item: T) -> T;
    }
}
struct Source;
macro_rules! implement {
    ($bound:ty) => {
        impl provider::Read<u8> for Source {
            fn read(&self, item: u8) -> u8 {
                item
            }
        }
        fn read(item: &Source) -> u8 {
            <Source as $bound>::read(item, 42)
        }
    };
}
implement!(provider::Read<u8>);
fn main() {
    let _ = read(&Source);
}
