fn get<K>(key: &dyn Fn(&u8) -> K) -> K { key(&4u8) }
fn main() {
    let x = 1u8;
    let f = |_: &u8| &x;
    let returned = get(&f);
    let _ = *returned;
}
