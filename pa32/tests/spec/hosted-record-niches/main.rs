use core::convert::Infallible;
use core::mem::{offset_of, size_of};
#[repr(u8)]
#[derive(Clone, Copy)]
enum Tag {
    A,
    B,
}
#[derive(Clone, Copy)]
struct Span<T> {
    range: T,
    tag: Tag,
}
type Word = Span<[u32; 3]>;
#[derive(Clone, Copy)]
struct Error {
    at: u32,
    text: &'static [u8],
}
type Read = Result<Option<Word>, Error>;
type Never = Result<Infallible, Error>;
#[repr(C)]
struct Ordered {
    at: u64,
    enabled: bool,
}
struct Tail {
    at: u64,
    enabled: bool,
    byte: u8,
}
const WORD: Option<Word> = Some(Span {
    range: [11, 8, 5],
    tag: Tag::B,
});
const DATA: [Read; 4] = [
    Ok(Some(Span {
        range: [9, 5, 3],
        tag: Tag::A,
    })),
    Ok(WORD),
    Ok(None),
    Err(Error {
        at: 2,
        text: b"bad",
    }),
];
#[inline(never)]
fn branch(read: Read) -> Result<Option<Word>, Never> {
    match read {
        Ok(w) => Ok(w),
        Err(e) => Err(Err(e)),
    }
}
fn main() {
    assert_eq!(offset_of!(Ordered, enabled), 8);
    let tail = Tail {
        at: 9,
        enabled: true,
        byte: 5,
    };
    assert!(offset_of!(Tail, byte) < size_of::<Tail>());
    assert!(tail.enabled && tail.at + u64::from(tail.byte) == 14);
    let mut sum = 0;
    for item in DATA {
        sum += match branch(item) {
            Ok(Some(word)) => match word.tag {
                Tag::A => word.range[1],
                Tag::B => word.range[0],
            },
            Ok(None) => 1,
            Err(Err(error)) => error.at + error.text.len() as u32,
            Err(Ok(never)) => match never {},
        };
    }
    assert_eq!(sum, 22);
    let items: [Option<&[u8]>; 3] = [Some(b""), None, Some(b"ok")];
    assert_eq!(items[0], Some(&b""[..]));
    assert_eq!(items[1], None);
    assert_eq!(items[2], Some(&b"ok"[..]));
    println!("{sum}");
}
