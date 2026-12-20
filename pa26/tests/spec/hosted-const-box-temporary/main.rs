struct Entry {
    value: u16,
}
enum Role {
    Stored(Box<Entry>),
    Direct(u16),
}
const fn inspect(role: &Role) -> u16 {
    match role {
        Role::Stored(entry) => entry.value,
        Role::Direct(value) => *value,
    }
}
const FIRST: u16 = inspect(&Role::Direct(9));
fn main() {
    let role = Role::Stored(Box::new(Entry { value: 17 }));
    assert_eq!(inspect(&role) + FIRST, 26);
}
