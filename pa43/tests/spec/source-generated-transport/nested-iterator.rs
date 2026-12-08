#[cfg(not(rustc_oracle))]
use Maybe::{Absent, Present};
#[cfg(rustc_oracle)]
use core::{
    iter::FusedIterator,
    option::Option::{None as Absent, Some as Present},
};

pub fn generic_stream<T: Copy, const FIRST: u8, const SECOND: u8>(
    seed: T,
) -> impl FusedIterator<Item = (T, u8)> {
    gen move {
        let first = {
            let mut child = gen move { yield (seed, FIRST) };
            match Iterator::next(&mut child) {
                Present(pair) => pair,
                Absent => (seed, 0u8),
            }
        };
        let table = [[(seed, SECOND)]];
        let saved = ((seed, SECOND), table[0usize][{ yield first; 0usize }]);
        yield (saved.0.0, saved.1.1);
    }
}
