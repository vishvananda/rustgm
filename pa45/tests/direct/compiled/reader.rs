// An external provider would supply a byte with no caller preconditions.
// The slice-only client links without that provider.
unsafe extern "C" {
    safe fn optional_input_byte() -> u8;
}

pub struct Reader {
    pub bytes: &'static [u8],
    pub index: usize,
}

pub type Byte = Result<Option<u8>, Box<u32>>;

#[inline]
pub const fn next_index(index: u8) -> u8 {
    index + 1
}

pub trait Input {
    fn peek(&mut self) -> Byte;
}

impl Input for Reader {
    #[inline]
    fn peek(&mut self) -> Byte {
        if self.index < self.bytes.len() {
            Ok(Some(self.bytes[self.index]))
        } else {
            Ok(None)
        }
    }
}

impl Reader {
    #[inline]
    pub fn read(&mut self, external: bool) -> Byte {
        if external {
            Ok(Some(optional_input_byte()))
        } else {
            self.peek()
        }
    }
}

#[inline(never)]
pub fn callback() -> fn(&mut Reader) -> Byte {
    Reader::peek
}

#[inline(never)]
pub fn through_object(input: &mut dyn Input) -> Byte {
    input.peek()
}
