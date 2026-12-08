use std::cell::Cell;
use std::ops::{Deref, DerefMut};

struct Element<'a> {
    value: u8,
    drops: &'a Cell<u8>,
}

impl Drop for Element<'_> {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}

fn verify_owned_items() {
    let drops = Cell::new(0);
    let elements = [
        Element {
            value: 1,
            drops: &drops,
        },
        Element {
            value: 3,
            drops: &drops,
        },
        Element {
            value: 5,
            drops: &drops,
        },
    ];
    let mut sum = 0;
    for element in elements {
        sum += element.value;
    }
    assert_eq!((sum, drops.get()), (9, 3));

    let elements = vec![
        Element {
            value: 7,
            drops: &drops,
        },
        Element {
            value: 11,
            drops: &drops,
        },
        Element {
            value: 13,
            drops: &drops,
        },
    ];
    for element in elements {
        assert_eq!(element.value, 7);
        break;
    }
    assert_eq!(drops.get(), 6);
}

fn verify_ranges_and_adapters() {
    let mut inclusive = 253u8..=255;
    assert_eq!(inclusive.next(), Some(253));
    assert_eq!(inclusive.next_back(), Some(255));
    assert_eq!(inclusive.next(), Some(254));
    assert_eq!(inclusive.next(), None);
    assert_eq!(inclusive.next_back(), None);

    let mut weighted = 0;
    for (index, (left, right)) in [3u32, 5, 7].into_iter().zip([11u32, 13, 17]).enumerate() {
        weighted += (index as u32 + 1) * left * right;
    }
    assert_eq!(weighted, 520);
}

struct Bytes([u8; 3]);

impl Deref for Bytes {
    type Target = [u8; 3];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Bytes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

fn set_second(bytes: &mut [u8; 3]) {
    bytes[1] = 9;
}

fn verify_source_coercion() {
    let mut bytes = Box::new(Bytes([2, 4, 8]));
    set_second(&mut bytes);
    assert_eq!(bytes.len(), 3);
    assert_eq!(&bytes[1..], &[9, 8]);
}

fn main() {
    verify_owned_items();
    verify_ranges_and_adapters();
    verify_source_coercion();
    println!("owned iteration, inclusive bounds and source dereference matched");
}
