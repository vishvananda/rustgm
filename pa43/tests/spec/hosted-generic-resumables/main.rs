#![feature(coroutines, coroutine_trait, gen_blocks, stmt_expr_attributes)]

use std::{
    iter::FusedIterator,
    ops::{Coroutine, CoroutineState},
    pin::Pin,
};

fn iterator<T: Copy, const N: usize>(value: T) -> impl FusedIterator<Item = (T, usize)> {
    gen move {
        let saved = (value, N);
        yield saved;
        yield (saved.0, saved.1 + 1);
    }
}

fn coroutine<T: Copy, const N: usize>(
    saved: T,
) -> impl Coroutine<T, Yield = (T, usize), Return = (T, T)> {
    #[coroutine]
    static move |first: T| {
        let next = yield (first, N);
        let last = yield (saved, N + 1);
        (next, last)
    }
}

fn main() {
    let mut narrow = iterator::<u8, 3>(11);
    let mut wide = iterator::<u32, 19>(73_000);
    assert_eq!(narrow.next(), Some((11, 3)));
    assert_eq!(wide.next(), Some((73_000, 19)));
    assert_eq!(narrow.next(), Some((11, 4)));
    assert_eq!(wide.next(), Some((73_000, 20)));
    assert_eq!(narrow.next(), None);
    assert_eq!(wide.next(), None);
    assert_eq!(narrow.next(), None);
    assert_eq!(wide.next(), None);

    let mut small = coroutine::<u8, 13>(31);
    let mut large = coroutine::<u32, 29>(71_000);
    let mut small = unsafe { Pin::new_unchecked(&mut small) };
    let mut large = unsafe { Pin::new_unchecked(&mut large) };
    assert_eq!(small.as_mut().resume(17), CoroutineState::Yielded((17, 13)));
    assert_eq!(
        large.as_mut().resume(53_000),
        CoroutineState::Yielded((53_000, 29))
    );
    assert_eq!(small.as_mut().resume(41), CoroutineState::Yielded((31, 14)));
    assert_eq!(
        large.as_mut().resume(83_000),
        CoroutineState::Yielded((71_000, 30))
    );
    assert_eq!(
        small.as_mut().resume(47),
        CoroutineState::Complete((41, 47))
    );
    assert_eq!(
        large.as_mut().resume(97_000),
        CoroutineState::Complete((83_000, 97_000))
    );
    println!("generic iterators exhausted and generic coroutines completed");
}
