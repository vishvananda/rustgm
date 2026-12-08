#[cfg(rustc_oracle)]
use core::iter::FusedIterator;

pub fn generic_stream<T: Copy, const FIRST: u8, const SECOND: u8>(
    seed: T,
) -> impl FusedIterator<Item = (T, u8)> {
    gen move {
        yield (seed, FIRST);
        yield (seed, SECOND);
    }
}
