#![feature(extern_types)]

unsafe extern "C" {
    pub type Handle;
    safe fn host_handle(second: bool) -> *const Handle;
    fn host_value(handle: *const Handle) -> u32;
    safe fn observe_imports(left: u32, right: u32, distinct: bool);
    safe fn observe_exports();
}

#[repr(C)]
pub struct Pair {
    first: *const Handle,
    second: *const Handle,
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_pick(pair: Pair, second: bool) -> *const Handle {
    if second { pair.second } else { pair.first }
}

fn main() {
    let choose: extern "C" fn(bool) -> *const Handle = host_handle;
    let first = choose(false);
    let second = choose(true);
    let (left, right) = unsafe { (host_value(first), host_value(second)) };
    observe_imports(left, right, first != second);
    observe_exports();
}
