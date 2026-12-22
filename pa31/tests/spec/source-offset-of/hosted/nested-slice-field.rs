#![feature(offset_of_slice)]

#[repr(C)]
struct Header<T: ?Sized> {
    tag: u8,
    payload: T,
}

fn main() {
    let nested = std::mem::offset_of!(Header<Header<[u32]>>, payload);
    let fixed = std::mem::offset_of!(Header<dyn Send>, tag);
    println!("{nested} {fixed}");
}
