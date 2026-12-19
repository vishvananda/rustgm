// The trait's results borrow from the receiver. Each impl returns the longer
// lifetime of its Self type, which the receiver's well-formedness implies.
enum Maybe<T> {
    Yes(T),
    No,
}

trait Reader {
    fn peek(&mut self) -> &u8;
    fn look(&self) -> &u8;
    fn next(&mut self) -> Maybe<&u8> {
        Maybe::No
    }
}

struct Cursor<'s> {
    byte: &'s u8,
    rest: &'s u8,
}

impl<'s> Reader for Cursor<'s> {
    fn peek(&mut self) -> &'s u8 {
        self.byte
    }

    fn look(&self) -> &'s u8 {
        self.rest
    }

    fn next(&mut self) -> Maybe<&'s u8> {
        let byte = self.byte;
        self.byte = self.rest;
        Maybe::Yes(byte)
    }
}

trait Source<T> {
    fn item(&mut self) -> &T;
}

struct Holder<'a, T> {
    item: &'a T,
}

impl<'a, T> Source<T> for Holder<'a, T> {
    fn item(&mut self) -> &'a T {
        self.item
    }
}

fn first<R: Reader>(reader: &mut R) -> u8 {
    let byte = *reader.peek();
    match reader.next() {
        Maybe::Yes(next) => byte + *next + *reader.look(),
        Maybe::No => 0,
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}

fn main() {
    let byte = 7u8;
    let rest = 30u8;
    let mut cursor = Cursor {
        byte: &byte,
        rest: &rest,
    };
    check(first(&mut cursor) == 44);
    check(*cursor.peek() == 30);
    let value = 5u16;
    let mut holder = Holder { item: &value };
    check(*holder.item() == 5);
}
