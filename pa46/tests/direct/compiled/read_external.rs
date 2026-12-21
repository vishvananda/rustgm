use reader::{Byte, Reader, next_index};

#[unsafe(no_mangle)]
pub extern "C" fn optional_input_byte() -> u8 {
    b'!'
}

fn main() {
    const SECOND: u8 = next_index(0);
    let last = std::hint::black_box(u8::MAX);
    assert_eq!(next_index(last), 0);
    let mut input = Reader {
        bytes: b"a",
        index: 0,
    };
    let read: fn(&mut Reader, bool) -> Byte = Reader::read;
    let read = std::hint::black_box(read);
    assert_eq!(read(&mut input, true).unwrap(), Some(b'!'));
    assert_eq!(read(&mut input, false).unwrap(), Some(b'a'));
    input.index = usize::from(SECOND);
    assert_eq!(input.read(false).unwrap(), None);
    assert_eq!(input.read(true).unwrap(), Some(b'!'));
}
