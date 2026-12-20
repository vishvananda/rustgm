use base::Value;

impl dyn Value {
    fn extra(&self) -> u8 {
        self.byte()
    }
}

fn main() {}
