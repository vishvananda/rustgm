trait Value {
    fn read(&self) -> u8;
}
struct Handle<T: ?Sized>(*const T);

trait Read {
    fn read(input: u8) -> u8;
}

impl Read for Handle<dyn Value + 'static> {
    fn read(input: u8) -> u8 {
        input
    }
}

fn read_short<'a>(_value: &'a dyn Value) -> u8 {
    Handle::<dyn Value + 'a>::read(17)
}

fn main() {
    let n = Handle::<dyn Value>::read(17);
    let _ = 1 / ((n == 17) as u8);
}
