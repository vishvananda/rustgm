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

struct Table(Vec<(String, u32)>);

impl std::ops::Index<&str> for Table {
    type Output = u32;
    fn index(&self, key: &str) -> &u32 {
        &self.0.iter().find(|(k, _)| k == key).unwrap().1
    }
}

fn mismatch(a: &Table, b: &Table) -> Option<u32> {
    a.0.iter().find_map(|(key, n)| (*n != b[key]).then_some(b[key]))
}

fn order<T: Ord, K: Ord>(values: &mut [T], key: impl Fn(&T) -> K) {
    values.sort_unstable_by(|a, b| (key(a), a).cmp(&(key(b), b)));
}

fn check_pair(items: &mut [String]) -> bool {
    let [a, b] = items else { return false };
    // Comparing with literals must let both local borrows end here.
    let pair = (Some(a.as_str()), Some(b.as_str()));
    let same = pair == (Some("red"), Some("blue"));
    a.clear();
    b.clear();
    same
}

// The later call supplies an integer to the outer closure. Only one
// comparison with u16 can take that argument.
struct Number(u16);
impl PartialEq<Number> for u16 {
    fn eq(&self, n: &Number) -> bool { *self == n.0 }
}

fn lookup(entries: &[(u16, i32)]) -> Option<i32> {
    let value = |index| {
        entries.iter().find_map(|&(key, n)| (key == index).then_some(n))
    };
    value(6)
}

// The vector is used again after each temporary Program drops.
#[derive(PartialEq)]
struct Program(Vec<u32>);

fn matches_program(values: Vec<Option<&Program>>) -> bool {
    let first = values == [Some(&Program(vec![3]))];
    let second = values == [Some(&Program(vec![5]))];
    first || second
}

fn main() {
    assert!(matches_program(vec![Some(&Program(vec![5]))]));
    assert!(!matches_program(vec![None]));
    let a = Table(vec![("key".to_string(), 42)]);
    let b = Table(vec![("key".to_string(), 17)]);
    assert_eq!(mismatch(&a, &b), Some(17));
    let mut values = [3, 1, 2];
    order(&mut values, |v| v % 2);
    assert_eq!(values, [2, 1, 3]);
    assert_eq!(lookup(&[(4, 19), (6, 42)]), Some(42));
    let mut pair = ["red".to_string(), "blue".to_string()];
    assert!(check_pair(&mut pair));
    assert!(pair.iter().all(String::is_empty));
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
