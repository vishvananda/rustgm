struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
impl Drop for Role {
    fn drop(&mut self) {}
}
const fn value(role: &Role) -> u16 {
    match role {
        Role::Direct(n) => *n,
        Role::Stored(_) => 0,
    }
}
const FIRST: u16 = value(&Role::Direct(9));
fn main() {
    let _ = 1 / ((FIRST == 9) as i32);
}
