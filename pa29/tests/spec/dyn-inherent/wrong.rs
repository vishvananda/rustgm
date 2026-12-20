use base::Value;

struct Item(u8);

impl Value for Item {
    fn byte(&self) -> u8 {
        self.0
    }
}

fn main() {
    let result = <dyn Value>::read(&42u8);
    let _ = 1 / ((result == 42) as u8);
}
