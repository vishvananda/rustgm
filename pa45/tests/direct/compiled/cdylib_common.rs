use std::sync::atomic::{AtomicUsize, Ordering};
static N: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
pub extern "C" fn shared_bump() -> usize {
    N.fetch_add(1, Ordering::Relaxed)
}
