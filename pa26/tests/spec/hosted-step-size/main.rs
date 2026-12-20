fn check(mut iter: Box<dyn Iterator<Item = u32>>) {
    assert_eq!(iter.size_hint(), (3, Some(3)));
    assert_eq!(iter.next(), Some(11));
    assert_eq!(iter.size_hint(), (2, Some(2)));
    assert_eq!(iter.next(), Some(13));
    assert_eq!(iter.next(), Some(15));
    assert_eq!(iter.next(), None);
    assert_eq!(iter.size_hint(), (0, Some(0)));
}

fn main() {
    let items = [10, 11, 12, 13, 14, 15];
    check(Box::new(items.into_iter().skip(1).take(5).step_by(2)));
    let boxed: Box<dyn Iterator<Item = u32>> = Box::new(10..16);
    check(Box::new(boxed.skip(1).step_by(2)));
}
