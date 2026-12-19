// A union field can view a `&str` as a reference to a transparent wrapper
// of `str`. The wrapper reference keeps the data address and the length,
// and its field is the original text.
#[repr(transparent)]
struct Raw {
    text: str,
}

union Text<'a> {
    text: &'a str,
    raw: &'a Raw,
}

union Bytes<'a> {
    text: &'a str,
    bytes: &'a [u8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Words {
    data: *const u8,
    len: usize,
}

union Parts<'a> {
    raw: &'a Raw,
    words: Words,
}

const fn wrap(text: &str) -> &Raw {
    unsafe { Text { text }.raw }
}

const fn unwrap(raw: &Raw) -> &str {
    unsafe { Text { raw }.text }
}

const fn bytes(text: &str) -> &[u8] {
    unsafe { Bytes { text }.bytes }
}

const NULL: &Raw = wrap("null");
const fn is_null(bytes: &[u8]) -> bool {
    match bytes {
        [b'n', b'u', b'l', b'l'] => true,
        _ => false,
    }
}

const FIELD: bool = is_null(bytes(&NULL.text));
const BACK: bool = is_null(bytes(unwrap(NULL)));
const LENGTH: usize = unsafe { Parts { raw: NULL }.words.len };

fn main() {
    check(FIELD);
    check(BACK);
    check(LENGTH == 4);
    let local = wrap("ab");
    match bytes(&local.text) {
        [b'a', b'b'] => {}
        _ => check(false),
    }
    check(unsafe { Parts { raw: local }.words.len } == 2);
}
