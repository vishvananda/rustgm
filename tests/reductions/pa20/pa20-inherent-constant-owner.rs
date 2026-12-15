enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    const NONE: Self = Self::Empty;
}

trait Record: Sized {
    #[cfg(not(wrong_owner))]
    const DEFAULT: Slot<Self> = Slot::NONE;
    #[cfg(wrong_owner)]
    const DEFAULT: Slot<Self> = Slot::<u32>::NONE;
}

impl Record for u8 {}

fn main() {
    let _value = u8::DEFAULT;
}
