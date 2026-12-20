use std::collections::BTreeMap;

fn count(seen: &BTreeMap<u32, u8>, values: &[u8], needle: u8) -> usize {
    let unplaced = |key| {
        #[cfg(not(wrong_index))]
        let indices = 0..;
        #[cfg(wrong_index)]
        let indices = 0i32..;
        indices
            .zip(values)
            .filter(|(index, value)| **value == key && !seen.contains_key(index))
            .count()
    };
    unplaced(needle)
}

fn main() {
    let seen = BTreeMap::from([(2, 8)]);
    assert_eq!(count(&seen, &[7, 8, 8, 8], 8), 2);
    assert_eq!(count(&seen, &[7, 8, 7], 7), 1);
}
