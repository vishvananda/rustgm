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
}
#[cfg(not(rustc_oracle))]
use provider::{Context, Future, Pin, Poll};

#[cfg(rustc_oracle)]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};


#[cfg(not(rustc_oracle))]
use provider::IntoFuture;
#[cfg(rustc_oracle)]
use std::future::IntoFuture;

pub struct Counter;
impl Future for Counter {
    type Output = u16;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Ready(37)
    }
}

pub struct Start;
impl IntoFuture for Start {
    type Output = u16;
    type IntoFuture = Counter;
    fn into_future(self) -> Counter { Counter }
}
