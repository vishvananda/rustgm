// `'s` and the method's own `'a` are unrelated: nothing implies `'s: 'a`.
trait Reader {
    fn pick<'a>(&mut self, other: &'a u8) -> &'a u8;
}

struct Cursor<'s> {
    byte: &'s u8,
}

impl<'s> Reader for Cursor<'s> {
    fn pick<'a>(&mut self, _other: &'a u8) -> &'s u8 {
        self.byte
    }
}

fn main() {}
