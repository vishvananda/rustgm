#![feature(ptr_metadata)]

struct Record<T: ?Sized> {
    tag: u8,
    tail: T,
}

trait Value {
    fn value(&self) -> u32;
}
impl Value for u32 {
    fn value(&self) -> u32 {
        *self
    }
}

fn main() {
    let r: &Record<dyn Value> = &Record { tag: 3, tail: 17u32 };
    let table = std::ptr::metadata(r as *const Record<dyn Value>);
    println!("{} {} {} {}", r.tag, r.tail.value(), table.size_of(), table.align_of());
}
