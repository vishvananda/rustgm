#![no_std]

fn apply((f,): (impl Fn() -> Result<u8, ()>,)) -> Result<u8, ()> {
    f()
}

pub fn run() -> Result<u8, ()> {
    #[cfg(not(wrong_error))]
    let callback = || Ok(1u8);
    #[cfg(wrong_error)]
    let callback = || Err(1u8);
    apply((callback,))
}
