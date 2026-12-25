struct Record<T> { value: T }

impl<T> Record<T> {
    fn build() {
        let _ = Self { value: 7u8 };
    }
}

fn main() { Record::<u16>::build(); }
