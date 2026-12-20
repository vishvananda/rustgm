trait Source<Tag> {
    type Item;
    type Values: IntoIterator<Item = Self::Item>;

    fn values(tag: Tag) -> Self::Values;
}

struct Table;
impl Source<u8> for Table {
    type Item = u16;
    type Values = Vec<u16>;

    fn values(tag: u8) -> Self::Values {
        vec![u16::from(tag), 300]
    }
}

impl Source<u16> for Table {
    type Item = u32;
    type Values = Vec<u32>;

    fn values(tag: u16) -> Self::Values {
        vec![u32::from(tag), 70000]
    }
}

fn transform<T, S: Source<T>, F: FnMut(S::Item) -> S::Item>(tag: T, f: F) -> Vec<S::Item> {
    S::values(tag).into_iter().map(f).collect()
}

fn main() {
    let a = transform::<_, Table, _>(4u8, |n| n + 1);
    let b = transform::<_, Table, _>(2u16, |n| n * 2);
    let c = transform::<_, Table, _>(8u8, |n| n - 1);
    assert_eq!(a, [5u16, 301]);
    assert_eq!(b, [4u32, 140000]);
    assert_eq!(c, [7u16, 299]);
    #[cfg(wrong_item)]
    {
        let _: Vec<u32> = c;
    }
}
