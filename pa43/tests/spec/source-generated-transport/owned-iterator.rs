#[cfg(rustc_oracle)]
use core::iter::FusedIterator;

#[cfg(not(rustc_oracle))]
#[lang = "drop"]
pub const trait Drop {
    fn drop(&mut self);
}

#[cfg(rustc_oracle)]
mod trace {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

    static TRACE: AtomicU32 = AtomicU32::new(0);

    pub fn record(digit: u8) {
        TRACE.store(TRACE.load(Relaxed) * 10 + u32::from(digit), Relaxed);
    }

    pub fn read() -> u32 {
        TRACE.load(Relaxed)
    }
}

#[cfg(not(rustc_oracle))]
mod trace {
    unsafe extern "C" {
        fn trace_record(digit: u8);
        fn trace_read() -> u32;
    }

    pub fn record(digit: u8) {
        unsafe { trace_record(digit) };
    }

    pub fn read() -> u32 {
        unsafe { trace_read() }
    }
}

pub struct Token(pub u8);

impl Drop for Token {
    fn drop(&mut self) {
        trace::record(self.0);
    }
}

pub fn read_trace() -> u32 {
    trace::read()
}

pub fn owned_stream() -> impl FusedIterator<Item = Token> {
    gen {
        {
            let _before_yield = Token(1u8);
        }
        yield Token(2u8);
        let _before_exhaustion = Token(3u8);
    }
}
