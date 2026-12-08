#[cfg(not(rustc_oracle))]
#[lang = "drop"]
pub const trait Drop {
    fn drop(&mut self);
}

#[cfg(not(rustc_oracle))]
impl Clone for bool {
    fn clone(&self) -> Self {
        *self
    }
}
#[cfg(not(rustc_oracle))]
impl Copy for bool {}

#[cfg(rustc_oracle)]
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

#[cfg(rustc_oracle)]
static TRACE: AtomicU32 = AtomicU32::new(0);

#[cfg(not(rustc_oracle))]
unsafe extern "C" {
    fn record_drop(digit: u8);
    fn read_drop_trace() -> u32;
}

pub fn trace() -> u32 {
    #[cfg(rustc_oracle)]
    {
        TRACE.load(Relaxed)
    }
    #[cfg(not(rustc_oracle))]
    unsafe {
        read_drop_trace()
    }
}

pub struct Output(pub u8);

impl Drop for Output {
    fn drop(&mut self) {
        #[cfg(rustc_oracle)]
        TRACE.store(trace() * 10 + u32::from(self.0), Relaxed);
        #[cfg(not(rustc_oracle))]
        unsafe {
            record_drop(self.0);
        }
    }
}

pub async fn owned(early: bool) -> Output {
    let _witness = Output(1);
    if early {
        return Output(2);
    }
    Output(3)
}
