pub enum Side {
    Left,
    Right,
}

pub use Side as Shade;

pub enum Event<T> {
    Missing,
    Value(T),
}
