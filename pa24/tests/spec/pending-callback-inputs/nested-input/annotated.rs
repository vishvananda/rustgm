fn find(first: &u16, second: &u16) -> bool {
    let matches = |value: &u16| {
        let same = |register: &u16| register == value;
        same(&3) || same(&5)
    };
    matches(first) && matches(second)
}
fn main() {
    let _ = 1 / (find(&3, &5) as u32);
}
