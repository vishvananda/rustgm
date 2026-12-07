#![feature(coroutines, coroutine_trait, gen_blocks, stmt_expr_attributes)]

use std::{
    ops::{Coroutine, CoroutineState},
    pin::Pin,
    sync::atomic::{AtomicU8, Ordering},
};

static INPUT: AtomicU8 = AtomicU8::new(0);
static EFFECTS: AtomicU8 = AtomicU8::new(0);

fn observe(value: u8) -> u8 {
    EFFECTS.fetch_add(1, Ordering::Relaxed);
    value
}

fn main() {
    let mut closure = #[coroutine]
    static |first: u8| {
        let second = yield observe(first);
        let third = yield observe(first ^ second);
        first as u32 + (second as u32) * 10 + (third as u32) * 100
    };
    assert_eq!(EFFECTS.load(Ordering::Relaxed), 0);
    let mut frame = unsafe { Pin::new_unchecked(&mut closure) };
    assert_eq!(frame.as_mut().resume(11), CoroutineState::Yielded(11));
    assert_eq!(frame.as_mut().resume(42), CoroutineState::Yielded(33));
    assert_eq!(frame.as_mut().resume(7), CoroutineState::Complete(1131));
    assert_eq!(EFFECTS.load(Ordering::Relaxed), 2);
    check_yield_operands();
    check_iterator_operands();
    println!("yielded 11 33, returned 1131, effects 2");
    println!("call, binary and tuple operands survived three yields");
}

fn input() -> u8 {
    INPUT.load(Ordering::Relaxed)
}

fn digits(first: u8, second: u8, third: u8) -> u32 {
    first as u32 * 10_000 + second as u32 * 100 + third as u32
}

fn check_yield_operands() {
    let mut closure = #[coroutine]
    static |_: u8| {
        let packed = digits(input(), yield 15, input());
        let sum = input() as u32 + (yield 23) as u32;
        let pair = (input(), yield 31);
        packed * 1000 + sum * 100 + pair.0 as u32 * 10 + pair.1 as u32
    };
    let mut frame = unsafe { Pin::new_unchecked(&mut closure) };

    INPUT.store(3, Ordering::Relaxed);
    assert_eq!(frame.as_mut().resume(0), CoroutineState::Yielded(15));
    INPUT.store(7, Ordering::Relaxed);
    assert_eq!(frame.as_mut().resume(11), CoroutineState::Yielded(23));
    INPUT.store(9, Ordering::Relaxed);
    assert_eq!(frame.as_mut().resume(13), CoroutineState::Yielded(31));
    INPUT.store(8, Ordering::Relaxed);
    assert_eq!(
        frame.as_mut().resume(17),
        CoroutineState::Complete(31_109_107)
    );
}

fn check_iterator_operands() {
    let mut stream = gen {
        let packed = digits(
            input(),
            {
                yield 41;
                10
            },
            input(),
        );
        yield packed;
    };

    INPUT.store(4, Ordering::Relaxed);
    assert_eq!(stream.next(), Some(41));
    INPUT.store(8, Ordering::Relaxed);
    assert_eq!(stream.next(), Some(41_008));
    assert_eq!(stream.next(), None);
    assert_eq!(stream.next(), None);
}
