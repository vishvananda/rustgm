use std::{rc::Rc, sync::Arc};

trait Read {
    fn read(&self) -> u32;
}

impl Read for u32 {
    fn read(&self) -> u32 {
        *self
    }
}

fn share<T: ?Sized>(value: Box<T>) -> Arc<T> {
    Arc::from(value)
}

fn main() {
    let data: Box<[u32]> = Box::new([4, 7, 9]);
    let numbers = share(data);
    let empty: Box<[u8]> = Box::new([]);
    let bytes: Rc<[u8]> = Rc::from(empty);
    let object: Box<dyn Read> = Box::new(42_u32);
    let reader = share(object);
    println!(
        "{} {} {} {}",
        numbers.len(),
        numbers[1],
        bytes.len(),
        reader.read()
    );
}
