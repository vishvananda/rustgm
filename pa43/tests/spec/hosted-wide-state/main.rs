use std::{future::Future, pin::Pin, task::{Context, Poll, Waker}};

struct Once(bool);

impl Future for Once {
    type Output = u8;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        let once = unsafe { self.get_unchecked_mut() };
        if once.0 {
            Poll::Ready(3)
        } else {
            once.0 = true;
            Poll::Pending
        }
    }
}

macro_rules! sixteen_awaits {
    () => {
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
        Once(false).await;
    };
}

macro_rules! sixty_four_awaits {
    () => {
        sixteen_awaits!();
        sixteen_awaits!();
        sixteen_awaits!();
        sixteen_awaits!();
    };
}

async fn wide() -> u8 {
    sixty_four_awaits!();
    sixty_four_awaits!();
    sixty_four_awaits!();
    sixty_four_awaits!();
    42
}

fn main() {
    let mut future = wide();
    let mut context = Context::from_waker(Waker::noop());
    let mut count = 0u16;
    loop {
        let pinned = unsafe { Pin::new_unchecked(&mut future) };
        match pinned.poll(&mut context) {
            Poll::Pending => count += 1,
            Poll::Ready(value) => {
                println!("{count} {value}");
                break;
            }
        }
    }
}
