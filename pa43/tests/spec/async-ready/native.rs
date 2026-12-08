#![cfg_attr(rustc_oracle, no_main)]
#![feature(const_trait_impl)]
#![cfg_attr(
    not(rustc_oracle),
    feature(no_core, lang_items, rustc_attrs, auto_traits, intrinsics, pattern_types)
)]
#![cfg_attr(not(rustc_oracle), no_core)]
#![allow(internal_features, dead_code)]

// Source role declarations for the RustGM fixture.
#[cfg(not(rustc_oracle))]
mod provider {
    #[lang = "pointee_sized"]
    pub trait PointeeSized {}
    #[lang = "meta_sized"]
    pub trait MetaSized: PointeeSized {}
    #[lang = "sized"]
    pub trait Sized: MetaSized {}
    #[lang = "freeze"]
    pub unsafe auto trait Freeze {}
    #[lang = "destruct"]
    #[rustc_deny_explicit_impl]
    #[rustc_dyn_incompatible_trait]
    pub const trait Destruct: PointeeSized {}
    #[lang = "legacy_receiver"]
    pub trait LegacyReceiver: PointeeSized {}
    impl<T: PointeeSized> LegacyReceiver for &T {}
    impl<T: PointeeSized> LegacyReceiver for &mut T {}
    #[lang = "pin"]
    #[repr(transparent)]
    pub struct Pin<P> {
        pointer: P,
    }
    impl<P> Pin<P> {
        pub unsafe fn get_unchecked_mut(self) -> P {
            self.pointer
        }

        #[lang = "new_unchecked"]
        pub const unsafe fn new_unchecked(pointer: P) -> Self {
            Self { pointer }
        }
    }
    #[lang = "deref"]
    pub trait Deref: PointeeSized {
        #[lang = "deref_target"]
        type Target: PointeeSized;
        fn deref(&self) -> &Self::Target;
    }
    impl<T: PointeeSized> Deref for Pin<&mut T> {
        type Target = T;
        fn deref(&self) -> &T {
            &*self.pointer
        }
    }
    impl<T: PointeeSized> LegacyReceiver for Pin<&mut T> {}
    #[lang = "clone"]
    pub trait Clone: Sized {
        #[lang = "clone_fn"]
        fn clone(&self) -> Self;
    }
    #[lang = "copy"]
    pub trait Copy: Clone {}
    impl Clone for u8 {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for u8 {}
    impl Clone for bool {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for bool {}
    #[lang = "add"]
    pub trait Add<Rhs = Self> {
        type Output;
        fn add(self, rhs: Rhs) -> Self::Output;
    }
    impl Add for f64 {
        type Output = f64;
        fn add(self, rhs: f64) -> f64 {
            self + rhs
        }
    }
    #[lang = "bitxor"]
    pub trait BitXor<Rhs = Self> {
        type Output;
        fn bitxor(self, rhs: Rhs) -> Self::Output;
    }
    impl BitXor for u8 {
        type Output = u8;
        fn bitxor(self, rhs: u8) -> u8 {
            self ^ rhs
        }
    }
    #[lang = "phantom_data"]
    pub struct PhantomData<T: PointeeSized>;

    #[macro_export]
    #[rustc_builtin_macro(pattern_type)]
    macro_rules! pattern_type {
        ($($arg:tt)*) => {};
    }

    #[repr(transparent)]
    #[rustc_nonnull_optimization_guaranteed]
    #[rustc_diagnostic_item = "NonNull"]
    pub struct NonNull<T: PointeeSized> {
        pointer: crate::pattern_type!(*const T is !null),
    }

    #[lang = "panic_location"]
    pub struct Location<'a> {
        filename: NonNull<str>,
        line: u32,
        col: u32,
        _filename: PhantomData<&'a str>,
    }

    #[rustc_intrinsic]
    pub const fn caller_location() -> &'static Location<'static>;

    impl Clone for u32 {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for u32 {}

    impl Clone for usize {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for usize {}

    impl<T: PointeeSized> Clone for *mut T {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl<T: PointeeSized> Copy for *mut T {}

    #[lang = "index"]
    pub const trait Index<Idx: ?Sized> {
        #[rustc_diagnostic_item = "IndexOutput"]
        type Output: ?Sized;

        #[rustc_no_implicit_autorefs]
        #[track_caller]
        fn index(&self, index: Idx) -> &Self::Output;
    }

    #[lang = "index_mut"]
    pub const trait IndexMut<Idx: ?Sized>: [const] Index<Idx> {
        #[rustc_no_implicit_autorefs]
        #[track_caller]
        fn index_mut(&mut self, index: Idx) -> &mut Self::Output;
    }

    impl Index<usize> for [u8; 3] {
        type Output = u8;

        fn index(&self, index: usize) -> &u8 {
            let [a, b, c] = self;
            match index {
                0 => a,
                1 => b,
                2 => c,
                _ => panic_bounds_check(index, 3),
            }
        }
    }

    impl IndexMut<usize> for [u8; 3] {
        fn index_mut(&mut self, index: usize) -> &mut u8 {
            let [a, b, c] = self;
            match index {
                0 => a,
                1 => b,
                2 => c,
                _ => panic_bounds_check(index, 3),
            }
        }
    }

    unsafe extern "C" {
        safe fn abort() -> !;
        safe fn rg_check_future_caller(line: u32);
        safe fn _Exit(status: i32) -> !;
    }
    #[lang = "panic_const_async_fn_resumed"]
    #[track_caller]
    pub fn completed_future() -> ! {
        rg_check_future_caller(caller_location().line);
        abort()
    }
    #[lang = "panic_const_async_fn_resumed_panic"]
    #[track_caller]
    pub fn poisoned_future() -> ! {
        _Exit(20)
    }
    #[lang = "panic_bounds_check"]
    #[track_caller]
    pub fn panic_bounds_check(_index: usize, _length: usize) -> ! {
        abort()
    }
    #[lang = "Poll"]
    pub enum Poll<T> {
        #[lang = "Ready"]
        Ready(T),
        #[lang = "Pending"]
        Pending,
    }
    #[lang = "Context"]
    pub struct Context<'a> {
        token: &'a (),
    }
    #[lang = "future_trait"]
    pub trait Future {
        #[lang = "future_output"]
        type Output;
        #[lang = "poll"]
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output>;
    }
    pub trait IntoFuture {
        type Output;
        type IntoFuture: Future<Output = Self::Output>;
        #[lang = "into_future"]
        fn into_future(self) -> Self::IntoFuture;
    }
    impl<F: Future> IntoFuture for F {
        type Output = F::Output;
        type IntoFuture = F;
        fn into_future(self) -> Self { self }
    }
    pub fn context() -> Context<'static> {
        Context { token: &() }
    }
}
#[cfg(not(rustc_oracle))]
use provider::{Context, Copy, Future, IntoFuture, Pin, Poll, context};

#[cfg(rustc_oracle)]
use std::{
    future::{Future, IntoFuture},
    pin::Pin,
    task::{Context, Poll},
};

#[cfg(rustc_oracle)]
fn context() -> Context<'static> {
    Context::from_waker(std::task::Waker::noop())
}

async fn byte() -> u8 {
    259u16 as u8
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_byte() -> u8 {
    let mut future = byte();
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => loop {},
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_repoll_finished() {
    let mut future = byte();
    let mut cx = context();
    let _ = Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx);
    let _ = Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx);
}

async fn word(value: u64) -> u32 {
    value as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_word(value: u64) -> u32 {
    let mut future = word(value);
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => loop {},
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_drop_word(value: u64) {
    let _unpolled = word(value);
}

async fn flag() -> bool {
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_flag() -> bool {
    let mut future = flag();
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => loop {},
    }
}

async fn float(left: f32, right: f64) -> f64 {
    left as f64 + right
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_float(left: f32, right: f64) -> f64 {
    let mut future = float(left, right);
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => loop {},
    }
}

async fn wide() -> u128 {
    18_446_744_073_709_551_621
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_wide() -> u128 {
    let mut future = wide();
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => loop {},
    }
}

struct Start(u8);
struct Counter(u16);

impl IntoFuture for Start {
    type Output = u16;
    type IntoFuture = Counter;

    fn into_future(self) -> Counter {
        rg_record_dormant_event(10);
        Counter(self.0 as u16)
    }
}

impl Future for Counter {
    type Output = u16;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u16> {
        Poll::Pending
    }
}

async fn dormant(before: u8, value: u8) -> (u8, u16) {
    let saved = before;
    let ready = Start(value).await;
    (saved, ready)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_drop_suspending_future(before: u8, value: u8) {
    rg_record_dormant_event(1);
    {
        let _future = dormant(before, value);
    }
    rg_record_dormant_event(2);
}

struct StartPoll(u8);
struct PollCounter {
    state: u8,
    result: u8,
}

impl IntoFuture for StartPoll {
    type Output = u8;
    type IntoFuture = PollCounter;

    fn into_future(self) -> PollCounter {
        rg_record_suspend_event(10);
        PollCounter {
            state: 0,
            result: self.0,
        }
    }
}

impl Future for PollCounter {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let counter = unsafe { self.get_unchecked_mut() };
        match counter.state {
            0 => {
                counter.state = 1;
                rg_record_suspend_event(20);
                Poll::Pending
            }
            1 => {
                counter.state = 2;
                rg_record_suspend_event(21);
                Poll::Pending
            }
            _ => {
                rg_record_suspend_event(22);
                Poll::Ready(counter.result)
            }
        }
    }
}

async fn suspended(result: u8) -> u8 {
    StartPoll(result).await
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_resume_suspending_future(result: u8) {
    let mut future = suspended(result);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_cancel_suspending_future(result: u8) {
    {
        let mut future = suspended(result);
        let mut cx = context();
        record_poll(
            Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
            33,
        );
    }
    rg_record_suspend_event(34);
}

fn record_poll(poll: Poll<u8>, pending: u8) {
    match poll {
        Poll::Pending => rg_record_suspend_event(pending),
        Poll::Ready(value) => rg_record_suspend_event(value),
    }
}

async fn suspended_with_local(input: u8, result: u8) -> (u8, u8) {
    let saved = input;
    let ready = StartPoll(result).await;
    (saved, ready)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_resume_with_saved_local(input: u8, result: u8) {
    let mut future = suspended_with_local(input, result);
    let mut cx = context();
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

fn record_saved_poll(poll: Poll<(u8, u8)>, pending: u8) {
    match poll {
        Poll::Pending => rg_record_suspend_event(pending),
        Poll::Ready((saved, ready)) => {
            rg_record_suspend_event(ready);
            rg_record_suspend_event(saved);
        }
    }
}

async fn suspended_twice(input: u8, result: u8) -> (u8, u8) {
    let saved = input;
    let first = StartPoll(result).await;
    let second = StartPoll(first).await;
    (saved, second)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_two_awaits(input: u8, result: u8) {
    let mut future = suspended_twice(input, result);
    let mut cx = context();
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        33,
    );
    record_saved_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        34,
    );
}

unsafe extern "C" {
    fn rg_observe_ready();
    safe fn rg_record_dormant_event(event: u8);
    safe fn rg_record_suspend_event(event: u8);
    safe fn rg_report_generic_ready(small: u8, tag: u8, wide: u32, other: u8);
}

async fn select_child(result: u8, direct: bool) -> u8 {
    let selected = if direct {
        StartPoll(result)
    } else {
        StartPoll(83)
    };
    selected.await
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_branched(result: u8, direct: bool) {
    let mut future = select_child(result, direct);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

async fn branch_on_resume(result: u8, direct: bool) -> u8 {
    let completed = StartPoll(result).await;
    if direct { completed } else { 83 }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_then_branch(result: u8, direct: bool) {
    let mut future = branch_on_resume(result, direct);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

async fn branch_between_awaits(result: u8, direct: bool) -> u8 {
    let first = StartPoll(result).await;
    let chosen = if direct { first } else { 83 };
    StartPoll(chosen).await
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_branch_between(result: u8, direct: bool) {
    let mut future = branch_between_awaits(result, direct);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        33,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        34,
    );
}

async fn alternate_awaits(result: u8, direct: bool) -> u8 {
    let selected = if direct {
        let mask = result;
        StartPoll(result).await ^ mask
    } else {
        StartPoll(83).await
    };
    selected ^ result
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_alternate_awaits(result: u8, direct: bool) {
    let mut future = alternate_awaits(result, direct);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

struct SavedPair(u8, u8);

async fn suspend_with_pair(first: u8, second: u8, result: u8) -> (SavedPair, u8) {
    let saved = SavedPair(first, second);
    let ready = StartPoll(result).await;
    (saved, ready)
}

fn record_pair_poll(poll: Poll<(SavedPair, u8)>, pending: u8) {
    match poll {
        Poll::Pending => rg_record_suspend_event(pending),
        Poll::Ready((SavedPair(first, second), result)) => {
            rg_record_suspend_event(first);
            rg_record_suspend_event(second);
            rg_record_suspend_event(result);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_resume_with_saved_pair(first: u8, second: u8, result: u8) {
    let mut future = suspend_with_pair(first, second, result);
    let mut cx = context();
    record_pair_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_pair_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_pair_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

async fn suspend_with_capture(captured: SavedPair, result: u8) -> (SavedPair, u8) {
    let ready = StartPoll(result).await;
    (captured, ready)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_resume_with_owned_capture(first: u8, second: u8, result: u8) {
    let mut future = suspend_with_capture(SavedPair(first, second), result);
    let mut cx = context();
    record_pair_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        30,
    );
    record_pair_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        31,
    );
    record_pair_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        32,
    );
}

async fn ready_pair(choose: bool, first: u8, second: u8) -> SavedPair {
    if choose { SavedPair(first, second) } else { SavedPair(second, first) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_branched_ready(choose: bool, first: u8, second: u8) {
    let mut future = ready_pair(choose, first, second);
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Ready(SavedPair(first, second)) => {
            rg_record_suspend_event(first);
            rg_record_suspend_event(second);
        }
        Poll::Pending => rg_record_suspend_event(250),
    }
}

async fn generic_ready<T: Copy, const N: u8>(capture: T) -> (T, u8) {
    (capture, N)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_generic_ready(small: u8, wide: u32) {
    let _unpolled = generic_ready::<u8, 9>(small);
    let mut narrow = generic_ready::<u8, 5>(small);
    let mut wide = generic_ready::<u32, 7>(wide);
    let mut cx = context();
    match (
        Future::poll(unsafe { Pin::new_unchecked(&mut narrow) }, &mut cx),
        Future::poll(unsafe { Pin::new_unchecked(&mut wide) }, &mut cx),
    ) {
        (Poll::Ready((a, b)), Poll::Ready((c, d))) => rg_report_generic_ready(a, b, c, d),
        _ => rg_record_suspend_event(250),
    }
}

async fn suspended_const<const N: u8>(result: u8) -> u8 {
    let ready = StartPoll(result).await;
    ready ^ N
}

fn poll_suspended_const<const N: u8>(result: u8) {
    let mut future = suspended_const::<N>(result);
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 70);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 71);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 72);
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_const_specializations(result: u8) {
    poll_suspended_const::<5>(result);
    poll_suspended_const::<7>(result);
}

async fn project_saved_fields(mut saved: SavedPair) -> u8 {
    let ready = StartPoll(saved.0).await;
    saved.1 = saved.1 ^ ready;
    saved.0 ^ saved.1
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_saved_fields(first: u8, second: u8) {
    let mut future = project_saved_fields(SavedPair(first, second));
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 80);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 81);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 82);
}

enum SavedChoice {
    Pair(SavedPair),
    Value(u8),
}

async fn match_saved_choice(saved: SavedChoice) -> u8 {
    match saved {
        SavedChoice::Pair(pair) => {
            let ready = StartPoll(pair.0).await;
            pair.1 ^ ready
        }
        SavedChoice::Value(value) => StartPoll(value).await,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_saved_choice(first: u8, second: u8, pair: bool) {
    let choice = if pair { SavedChoice::Pair(SavedPair(first, second)) } else { SavedChoice::Value(first) };
    let mut future = match_saved_choice(choice);
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 90);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 91);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 92);
}

async fn repeat_with_array(mut next: u8, saved: [u8; 3]) -> u8 {
    let mut repeat = true;
    let ready = loop {
        let completed = StartPoll(next).await;
        if repeat {
            repeat = false;
            next = completed ^ 5;
        } else {
            break completed;
        }
    };
    let [first, _, last] = saved;
    first ^ last ^ ready
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_repeated_site(value: u8, first: u8, last: u8) {
    let mut future = repeat_with_array(value, [first, 111, last]);
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 100);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 101);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 102);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 103);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 104);
}

async fn index_saved_array(mut saved: [u8; 3], index: u8) -> u8 {
    let ready = StartPoll(47).await;
    let index = index as usize;
    saved[index] = saved[index] ^ ready;
    saved[index]
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_saved_index(index: u8) {
    let mut future = index_saved_array([17, 111, 13], index);
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 120);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 121);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 122);
}

async unsafe fn update_after_await(target: *mut u8, value: u8) -> u8 {
    let ready = StartPoll(value).await;
    unsafe {
        *target = *target ^ ready;
        *target
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_poll_saved_pointer(target: *mut u8, value: u8) {
    let mut future = unsafe { update_after_await(target, value) };
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 130);
    rg_record_suspend_event(unsafe { *target });
    unsafe { *target = 58; }
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 131);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 132);
}

async fn generic_suspending<T: Copy>(capture: T, result: u8) -> (T, u8) {
    let ready = StartPoll(result).await;
    (capture, ready)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_generic_suspending(small: u8, wide: u32) {
    let mut narrow = generic_suspending(small, 47);
    let mut wide = generic_suspending(wide, 83);
    let mut cx = context();
    match (
        Future::poll(unsafe { Pin::new_unchecked(&mut narrow) }, &mut cx),
        Future::poll(unsafe { Pin::new_unchecked(&mut wide) }, &mut cx),
    ) {
        (Poll::Pending, Poll::Pending) => rg_record_suspend_event(110),
        _ => rg_record_suspend_event(250),
    }
    match (
        Future::poll(unsafe { Pin::new_unchecked(&mut narrow) }, &mut cx),
        Future::poll(unsafe { Pin::new_unchecked(&mut wide) }, &mut cx),
    ) {
        (Poll::Pending, Poll::Pending) => rg_record_suspend_event(111),
        _ => rg_record_suspend_event(250),
    }
    match (
        Future::poll(unsafe { Pin::new_unchecked(&mut narrow) }, &mut cx),
        Future::poll(unsafe { Pin::new_unchecked(&mut wide) }, &mut cx),
    ) {
        (Poll::Ready((a, b)), Poll::Ready((c, d))) => rg_report_generic_ready(a, b, c, d),
        _ => rg_record_suspend_event(250),
    }
}

async fn immediate_child(input: u8) -> u8 {
    rg_record_suspend_event(112);
    input ^ 7
}

async fn poll_an_authored_child(input: u8) -> u8 {
    let ready = immediate_child(input).await;
    ready ^ 5
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_authored_child(input: u8) {
    let _unpolled = poll_an_authored_child(input);
    let mut future = poll_an_authored_child(input);
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 113);
}

async fn poll_a_suspending_child(input: u8) -> u8 {
    let ready = suspending_child(input).await;
    ready ^ 5
}

async fn suspending_child(input: u8) -> u8 {
    StartPoll(input).await
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_authored_suspension(input: u8) {
    let mut future = poll_a_suspending_child(input);
    let mut cx = context();
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 113);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 114);
    record_poll(Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx), 115);
}

static mut UNRELATED: u8 = 0;

fn main() {
    unsafe { rg_observe_ready() }
}

enum GuardInput {
    Left(u8),
    Right(u8),
}

fn guard_accepts(value: u8) -> bool {
    match value {
        0..=10 => false,
        _ => true,
    }
}

async fn guard_then_await(input: GuardInput) -> u8 {
    let saved = match input {
        GuardInput::Left(value) if guard_accepts(value) => value ^ 2,
        GuardInput::Left(value) => value ^ 1,
        GuardInput::Right(value) => value,
    };
    saved ^ StartPoll(47).await
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_guarded_choice(value: u8, left: bool) {
    let input = if left {
        GuardInput::Left(value)
    } else {
        GuardInput::Right(value)
    };
    let mut future = guard_then_await(input);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        140,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        141,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        142,
    );
}

async unsafe fn read_before_await(source: *mut u8, suspend: bool) -> u8 {
    (unsafe { *source })
        ^ if suspend {
            StartPoll(47).await
        } else {
            17
        }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_poll_saved_snapshot(source: *mut u8, suspend: bool) {
    let mut future = unsafe { read_before_await(source, suspend) };
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        150,
    );
    if suspend {
        unsafe { *source = 58 };
        record_poll(
            Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
            151,
        );
        record_poll(
            Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
            152,
        );
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_async_blocks() {
    let mut future = async {
        rg_record_suspend_event(200);
        StartPoll(47).await ^ 3
    };
    rg_record_suspend_event(199);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        201,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        202,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        203,
    );

    let mut immediate = async move {
        rg_record_suspend_event(205);
        33u8
    };
    rg_record_suspend_event(204);
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut immediate) }, &mut cx),
        206,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_poll_moved_async_block(input: u8) {
    let mut saved = input;
    let tag = 211u32;
    let mut future = async move {
        rg_record_suspend_event(tag as u8);
        let ready = StartPoll(51).await;
        saved ^ ready
    };
    saved = 13;
    rg_record_suspend_event(saved);
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        207,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        208,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        209,
    );
}

fn observe_arguments(first: u8, a: u8, b: u8, last: u8) -> u8 {
    rg_record_suspend_event(first);
    rg_record_suspend_event(a);
    rg_record_suspend_event(b);
    rg_record_suspend_event(last);
    first ^ a ^ b ^ last
}

async unsafe fn awaiting_in_arguments(source: *mut u8) -> u8 {
    observe_arguments(
        unsafe { *source },
        StartPoll(47).await,
        StartPoll(59).await,
        unsafe { *source },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_poll_awaiting_arguments(source: *mut u8) {
    let mut future = unsafe { awaiting_in_arguments(source) };
    let mut cx = context();
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        212,
    );
    unsafe { *source = 58 };
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        213,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        214,
    );
    unsafe { *source = 29 };
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        215,
    );
    record_poll(
        Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx),
        216,
    );
}
