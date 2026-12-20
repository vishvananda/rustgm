struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
const fn value(role: &Role) -> u16 {
    match role {
        Role::Direct(n) => *n,
        Role::Stored(_) => 0,
    }
}
const FIRST: u16 = value(&Role::Stored(DropMe));
fn main() {
    let _ = 1 / ((FIRST == 9) as i32);
}
