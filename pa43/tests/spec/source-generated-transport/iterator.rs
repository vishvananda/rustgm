#[cfg(rustc_oracle)]
use core::iter::FusedIterator;

pub fn stream(seed: u8) -> impl FusedIterator<Item = u8> {
    gen move {
        let remembered = seed;
        yield 22u8;
        yield remembered;
    }
}
