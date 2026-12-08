#[cfg(rustc_oracle)]
use core::iter::FusedIterator;

pub fn generic_stream<T: Copy, const N: u8>(seed: T) -> impl FusedIterator<Item = (T, u8)> {
    gen move {
        yield (seed, N);
        yield (seed, N + 1);
    }
}
