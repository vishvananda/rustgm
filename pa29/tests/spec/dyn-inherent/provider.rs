pub trait Value {
    fn byte(&self) -> u8;
}

impl dyn Value {
    pub fn read<T: Value>(item: &T) -> u8 {
        item.byte()
    }

    pub fn doubled(&self) -> u8 {
        self.byte() + self.byte()
    }
}
