use std::ops::Deref;

struct Word(u16);

impl Deref for Word {
    type Target = u16;
    fn deref(&self) -> &u16 {
        &self.0
    }
}

fn make() -> String {
    String::from("a")
}

fn main() {
    let text = [&make(), "middle", &make()].join("-");
    assert_eq!(text, "a-middle-a");
    let first = Word(41);
    let second = 1u16;
    let values = [&first, &second, &first];
    assert_eq!(*values[0] + *values[1], 42u16);
    let buffer = vec![1, 2];
    let other = &[3u8, 4][..];
    let parts = [&buffer, other, &buffer];
    assert_eq!(parts[0], [1, 2]);
    assert_eq!(parts[1], [3, 4]);
    #[cfg(wrong_slice)]
    let _ = [&vec![1, 2], &["different"][..]];
    #[cfg(wrong)]
    let _ = [&first, &5u32];
}
