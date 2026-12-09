#[cfg(rustc_oracle)]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

#[cfg(not(rustc_oracle))]
pub trait IntoFuture {
    type Output;
    type IntoFuture: Future<Output = Self::Output>;

    #[lang = "into_future"]
    fn into_future(self) -> Self::IntoFuture;
}

#[cfg(not(rustc_oracle))]
impl<F: Future> IntoFuture for F {
    type Output = F::Output;
    type IntoFuture = F;

    fn into_future(self) -> F {
        self
    }
}

struct Step(u8);

impl Future for Step {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        #[cfg(rustc_oracle)]
        let step = self.get_mut();
        #[cfg(not(rustc_oracle))]
        let step = self.pointer;
        match step.0 {
            0 => {
                step.0 = 1;
                Poll::Pending
            }
            _ => Poll::Ready(()),
        }
    }
}

pub async fn replace(value: &mut u32, next: u32) -> u32 {
    let previous = *value;
    Step(0).await;
    *value = next;
    previous
}
