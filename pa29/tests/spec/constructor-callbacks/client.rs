extern crate directory;
extern crate packet;

const SAVED: packet::Entry = directory::selected();

fn main() {
    match (SAVED.make)(SAVED.tag) {
        packet::Message::Data(42) => {}
        _ => {
            let _ = fail(0);
        }
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
