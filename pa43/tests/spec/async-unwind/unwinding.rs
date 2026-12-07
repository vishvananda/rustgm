#![cfg_attr(rustc_oracle, no_main)]
#![feature(const_trait_impl)]
#![cfg_attr(
    not(rustc_oracle),
    feature(no_core, lang_items, rustc_attrs, auto_traits)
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

    pub fn context() -> Context<'static> {
        Context { token: &() }
    }
}
#[cfg(not(rustc_oracle))]
use provider::{Context, Future, Pin, Poll, context};

#[cfg(rustc_oracle)]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

#[cfg(rustc_oracle)]
fn context() -> Context<'static> {
    Context::from_waker(std::task::Waker::noop())
}

#[cfg(not(rustc_oracle))]
use provider::IntoFuture;

#[cfg(rustc_oracle)]
use std::future::IntoFuture;

struct Start(u8);
struct Counter {
    state: u8,
    result: u8,
}

unsafe extern "C" {
    safe fn rg_record_suspend_event(event: u8);
}

unsafe extern "C-unwind" {
    safe fn rg_foreign_step(step: u8);
}

impl IntoFuture for Start {
    type Output = u8;
    type IntoFuture = Counter;

    fn into_future(self) -> Counter {
        rg_record_suspend_event(10);
        rg_foreign_step(0);
        Counter {
            state: 0,
            result: self.0,
        }
    }
}

impl Future for Counter {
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
                rg_foreign_step(1);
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
    Start(result).await
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rg_poll_child(result: u8) {
    let mut future = suspended(result);
    let mut cx = context();
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Pending => rg_record_suspend_event(30),
        Poll::Ready(value) => rg_record_suspend_event(value),
    }
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Pending => rg_record_suspend_event(31),
        Poll::Ready(value) => rg_record_suspend_event(value),
    }
    match Future::poll(unsafe { Pin::new_unchecked(&mut future) }, &mut cx) {
        Poll::Pending => rg_record_suspend_event(32),
        Poll::Ready(value) => rg_record_suspend_event(value),
    }
}

unsafe extern "C" {
    safe fn rg_unwinding_observe();
}

fn main() {
    rg_unwinding_observe();
}
