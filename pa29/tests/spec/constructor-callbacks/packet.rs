pub enum Message {
    Empty,
    Data(u8),
}

pub struct Entry {
    pub make: fn(u8) -> Message,
    pub tag: u8,
}

pub static DEFAULT: Entry = Entry {
    make: |_| Message::Empty,
    tag: 42,
};
