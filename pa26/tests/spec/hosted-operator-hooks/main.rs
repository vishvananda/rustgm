use std::cmp::Ordering;
use std::ops::{AddAssign, Deref, DerefMut};

struct Counter(i64);
impl AddAssign<i64> for Counter {
    fn add_assign(&mut self, rhs: i64) {
        self.0 += rhs;
    }
}

struct Buffer(Box<[u16; 6]>);
impl Deref for Buffer {
    type Target = [u16];

    fn deref(&self) -> &[u16] {
        &self.0[..]
    }
}
impl DerefMut for Buffer {
    fn deref_mut(&mut self) -> &mut [u16] {
        &mut self.0[..]
    }
}
impl Buffer {
    fn len(&self) -> usize {
        77
    }
}

fn main() {
    let left = (2u16, "ash", 11i32);
    let right = (2u16, "oak", 3i32);
    let later = (2u16, "oak", 4i32);
    assert!(left < right);
    assert!(right < later);
    assert_eq!(right.cmp(&right), Ordering::Equal);
    assert!("lime" < "linden");
    assert!("oak" != "oaks");
    assert!("z" < "é");

    let mut counter = Counter(30);
    counter += 12;
    let bits = (!&false, -&7i16, &3u32 << &5u8);
    assert_eq!(bits, (true, -7, 96));

    let index = &3usize;
    let word = 42u32;
    assert_eq!(word & (1 << index), 8);
    assert_eq!(word + (64 >> index), 50);

    let mut buffer = Buffer(Box::new([1, 2, 3, 4, 5, 6]));
    buffer[2..=4].copy_from_slice(&[30, 40, 50]);
    assert_eq!(&buffer[..=2], &[1, 2, 30]);
    assert_eq!(&buffer[3..], &[40, 50, 6]);
    println!(
        "{} {} {} {}",
        counter.0,
        buffer.len(),
        (&*buffer).len(),
        bits.2
    );
}
