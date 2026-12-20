use base::Value;

struct Item(u8);

impl Value for Item {
    fn byte(&self) -> u8 {
        self.0
    }
}

fn main() {
    let item = Item(21);
    let value: &dyn Value = &item;
    let result = value.doubled();
    let _ = 1 / ((result == 42) as u8);
}
