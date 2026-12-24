#![deny(dead_code, deprecated)]

#[deprecated]
#[derive(Clone, Copy)]
pub struct Old(pub u8);

struct Handle(u8);

impl Handle {
    fn new(v: u8) -> Self {
        Self(v)
    }

    fn read(&self) -> u8 {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.0;
    }
}

#[allow(deprecated)]
fn roundtrip(v: u8) -> u8 {
    let old = Old(v);
    let copy = old;
    copy.clone().0
}

fn main() {
    let h = Handle::new(42);
    println!("{}", roundtrip(h.read()));
}
