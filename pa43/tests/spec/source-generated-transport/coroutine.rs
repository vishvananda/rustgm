#[cfg(rustc_oracle)]
use core::ops::Coroutine;

pub fn coroutine(seed: u8) -> impl Coroutine<u8, Yield = u8, Return = u32> {
    #[coroutine]
    static move |initial: u8| {
        let saved = seed;
        let second = yield initial;
        yield second;
        let last = yield saved;
        last as u32
    }
}
