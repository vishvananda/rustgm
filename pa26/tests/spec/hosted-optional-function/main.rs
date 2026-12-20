struct Reader<T>(fn() -> Option<Box<T>>);
struct Writer<T>(fn(Option<Box<T>>) -> bool);
struct Foreign<T>(extern "C" fn() -> Option<Box<T>>);

fn present<T>(reader: Option<Reader<T>>) -> bool {
    reader.is_some()
}

fn missing<T>() -> bool {
    let writer: Option<Writer<T>> = None;
    let foreign: Option<Foreign<T>> = None;
    writer.is_none() && foreign.is_none()
}

fn byte() -> Option<Box<u8>> {
    Some(Box::new(9))
}

fn main() {
    assert!(!present::<u32>(None));
    assert!(missing::<u16>());
    assert!(present(Some(Reader(byte))));
    let read = Reader(byte);
    assert_eq!(*(read.0)().unwrap(), 9);
    #[cfg(wrong_result)]
    assert!(present::<u32>(Some(Reader(byte))));
}
