#[unsafe(no_mangle)]
pub fn selected(s: &[u32], index: usize) -> u32 {
    *relays::forward(s, index)
}

#[unsafe(no_mangle)]
pub fn through_boundary(s: &[u32], index: usize) -> u32 {
    *relays::boundary(s, index)
}

fn main() {
    let words = [11, 13, 17];
    let function: fn(&[u32], usize) -> &u32 = std::hint::black_box(relays::forward::<u32>);
    let mut calls = 0;
    for i in 0..words.len() {
        assert_eq!(selected(&words, i), words[i]);
        assert_eq!(through_boundary(&words, i), words[i]);
        assert!(std::ptr::eq(function(&words, i), &words[i]));
        assert_eq!(*relays::counted(&words, i, &mut calls), words[i]);
    }
    assert_eq!(calls, 3);
    assert_eq!(*relays::forward(&[4u8, 9], 1), 9);
    assert_eq!(relays::reversed(2u32, 7u32), 7);
    assert_eq!(relays::reversed(String::from("a"), String::from("b")), "b");
}
