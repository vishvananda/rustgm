use reader::{Input, Reader};

fn main() {
    let mut input = Reader {
        bytes: b"ab",
        index: 0,
    };
    let peek = reader::callback();
    for expected in [Some(b'a'), Some(b'b'), None] {
        assert_eq!(input.read(false).unwrap(), expected);
        assert_eq!(input.peek().unwrap(), expected);
        assert_eq!(peek(&mut input).unwrap(), expected);
        assert_eq!(reader::through_object(&mut input).unwrap(), expected);
        input.index += 1;
    }
}
