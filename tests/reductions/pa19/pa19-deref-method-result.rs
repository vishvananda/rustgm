trait Take<T> {
    fn take(self) -> T;
}

impl<T> Take<T> for (T,) {
    fn take(self) -> T {
        self.0
    }
}

pub fn read(x: &u8) -> u8 {
    *(x,).take()
}
