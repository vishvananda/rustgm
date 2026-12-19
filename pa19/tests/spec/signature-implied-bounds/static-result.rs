// The receiver implies `'s: 'r` for its own lifetime `'r`, never `'s: 'static`.
trait Reader {
    fn peek(&mut self) -> &'static u8;
}

struct Cursor<'s> {
    byte: &'s u8,
}

impl<'s> Reader for Cursor<'s> {
    fn peek(&mut self) -> &'s u8 {
        self.byte
    }
}

fn main() {}
