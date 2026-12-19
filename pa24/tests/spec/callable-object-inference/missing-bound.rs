struct Key(u8);

fn same<K: PartialEq>(key: &dyn Fn(&u8) -> K) -> bool {
    key(&1) == key(&2)
}

fn main() {
    let key = |value: &u8| Key(*value);
    let _ = same(&key);
}
