fn get<K>(key: &dyn Fn(&u8) -> K) -> K { key(&4u8) }
fn main() {
    let escaped;
    {
        let x = 1u8;
        let f = |_: &u8| &x;
        escaped = get(&f);
    }
    let _ = *escaped;
}
