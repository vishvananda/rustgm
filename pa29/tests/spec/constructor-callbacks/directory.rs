extern crate packet;

use packet::{Entry, Message};

pub static ENTRY: Entry = Entry {
    make: Message::Data,
    ..packet::DEFAULT
};

pub const fn selected() -> Entry {
    let current = &ENTRY;
    Entry {
        make: current.make,
        tag: current.tag,
    }
}
