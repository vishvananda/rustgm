fn same<K: PartialEq>(key: &dyn Fn(&u8) -> K) -> bool {
    key(&1) == key(&2)
}

fn main() {
    let mut calls = 0u8;
    let key = |value: &u8| {
        calls += 1;
        *value
    };
    let _ = same(&key);
}
