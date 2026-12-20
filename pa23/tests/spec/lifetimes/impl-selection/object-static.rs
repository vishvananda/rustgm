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

fn main() {
    let n = Handle::<dyn Value + 'static>::read(17);
    let _ = 1 / ((n == 17) as u8);
}
