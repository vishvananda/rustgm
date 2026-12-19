use std::ffi::{CStr, CString};

fn apply<T>(text: String, f: impl FnOnce(&CStr) -> Result<T, u8>) -> Result<T, u8> {
    f(&CString::new(text).map_err(|_| 1u8)?)
}

fn apply_utf8<T>(text: Vec<u8>, f: impl FnOnce(&str) -> Result<T, u8>) -> Result<T, u8> {
    f(&String::from_utf8(text).map_err(|_| 1u8)?)
}

fn main() {
    assert_eq!(apply("abc".into(), |s| Ok(s.to_bytes().len())), Ok(3));
    assert_eq!(apply("a\0b".into(), |_| Ok(3)), Err(1));
    assert_eq!(apply_utf8(vec![42], |s| Ok(s.len())), Ok(1));
    assert_eq!(apply_utf8(vec![255], |_| Ok(3)), Err(1));
}
