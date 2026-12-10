use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};

static LOG: AtomicU32 = AtomicU32::new(0);

struct DropTrace(u32);
impl Drop for DropTrace {
    fn drop(&mut self) {
        let cur = LOG.load(Ordering::SeqCst);
        LOG.store(cur * 10 + self.0, Ordering::SeqCst);
    }
}

fn trigger(code: u32) -> ! {
    let _g1 = DropTrace(1);
    let _g2 = DropTrace(2);
    panic!("pa45-unwind-{}", code);
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let caught = catch_unwind(AssertUnwindSafe(|| {
        trigger(42);
    }));
    let msg = match caught {
        Ok(()) => "unexpected-ok".to_string(),
        Err(payload) => {
            if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else {
                "other".to_string()
            }
        }
    };
    println!("caught={} drops={}", msg, LOG.load(Ordering::SeqCst));
}
