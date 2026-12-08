#[cfg(rustc_oracle)]
use core::ops::Coroutine;

pub fn generic_coroutine<T: Copy, const MARK: u8>(
    seed: T,
) -> impl Coroutine<T, Yield = (T, u8), Return = T> {
    #[coroutine]
    static move |first: T| {
        let previous = yield (first, MARK);
        yield (seed, MARK);
        previous
    }
}
