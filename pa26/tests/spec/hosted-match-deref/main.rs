use std::ops::{Deref, DerefMut};
use std::sync::Arc;

struct Config {
    name: Option<Arc<str>>,
}
impl Config {
    fn active(&self) -> bool {
        let name = match &self.name {
            Some(current) => current,
            None => "none",
        };
        name != "none"
    }
}

struct Counter(u8, u8);
impl Deref for Counter {
    type Target = u8;
    fn deref(&self) -> &u8 {
        &self.1
    }
}
impl DerefMut for Counter {
    fn deref_mut(&mut self) -> &mut u8 {
        &mut self.1
    }
}

fn increment(key: u8, a: &mut Counter, b: &mut Counter, fallback: &mut u8) {
    let count = match key {
        1 => a,
        2 => b,
        _ => fallback,
    };
    *count += 1;
}

#[cfg(wrong_target)]
fn mismatch(selected: bool, current: &Counter) {
    let _count = match selected {
        true => current,
        false => &0u16,
    };
}

fn main() {
    let config = Config {
        name: Some(Arc::from("ready")),
    };
    assert!(config.active());
    assert!(!Config { name: None }.active());

    let mut first = Counter(10, 3);
    let mut second = Counter(20, 5);
    let mut fallback = 7;
    for key in [0, 1, 2] {
        increment(key, &mut first, &mut second, &mut fallback);
    }
    assert_eq!(
        (first.0, first.1, second.0, second.1, fallback),
        (10, 4, 20, 6, 8)
    );
}
