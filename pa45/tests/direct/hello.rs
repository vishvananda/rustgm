use std::collections::HashMap;
fn main() {
    let mut counts = HashMap::new();
    for word in "a b a c a".split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut keys: Vec<_> = counts.iter().collect();
    keys.sort();
    println!("{keys:?} {}", std::env::args().count());
    let caught = std::panic::catch_unwind(|| panic!("boom {}", 7));
    println!("caught {}", caught.is_err());
}
