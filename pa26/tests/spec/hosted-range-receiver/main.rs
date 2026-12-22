fn main() {
    let values: &[u8] = &[1, 3, 5, 7, 9];
    let window = |index| {
        let start = index + 1usize;
        let rest = values.get(start..).unwrap();
        let pair = rest.get(..2).unwrap();
        pair[0] + pair[1]
    };
    assert_eq!(window(0usize), 8);
    assert_eq!(window(2usize), 16);
}
