// A call sees the trait's result, which borrows the cursor, not the impl's
// longer `&'s u8`.
trait Reader {
    fn peek(&mut self) -> &u8;
}

struct Cursor<'s> {
    byte: &'s u8,
}

impl<'s> Reader for Cursor<'s> {
    fn peek(&mut self) -> &'s u8 {
        self.byte
    }
}

fn main() {
    let value = 7u8;
    let byte;
    {
        let mut cursor = Cursor { byte: &value };
        byte = cursor.peek();
    }
    let _ = *byte;
}
