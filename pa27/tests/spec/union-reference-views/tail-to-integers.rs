// The data word of a wrapper reference is a pointer, not an integer.
#[repr(transparent)]
struct Raw {
    text: str,
}

union Words<'a> {
    text: &'a str,
    raw: &'a Raw,
    words: [usize; 2],
}

const RAW: &Raw = unsafe { Words { text: "null" }.raw };
const WORDS: [usize; 2] = unsafe { Words { raw: RAW }.words };

fn main() {
    let _ = WORDS;
}
