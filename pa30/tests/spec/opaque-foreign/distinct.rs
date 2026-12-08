#![feature(extern_types)]

unsafe extern "C" {
    type Handle;
    type Other;
    safe fn host_handle() -> *const Handle;
    safe fn use_other(handle: *const Other);
}

fn main() {
    use_other(host_handle());
}
