struct Handler<F>(F);

trait Narrow<T> {
    fn channel(&self) -> u8 {
        1
    }
}

impl<T, F: Fn(u8) -> Result<T, u8>> Narrow<T> for Handler<F> {}

trait General {
    fn channel(&self) -> u8 {
        2
    }
}

impl<F> General for Handler<F> {}

fn wide(n: u8) -> Result<u32, u16> {
    if n == 0 { Err(256) } else { Ok(n as u32) }
}

fn narrow(n: u8) -> Result<u32, u8> {
    Ok(n as u32)
}

fn main() {
    assert_eq!(Handler(wide).channel(), 2);
    assert_eq!(Narrow::channel(&Handler(narrow)), 1);
    #[cfg(ambiguous)]
    let _ = Handler(narrow).channel();
}
