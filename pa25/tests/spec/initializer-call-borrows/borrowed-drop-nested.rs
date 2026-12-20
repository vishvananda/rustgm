struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
const fn value(pair: &(u16, Role)) -> u16 {
    match &pair.1 {
        Role::Direct(n) => *n,
        Role::Stored(_) => 0,
    }
}
const FIRST: u16 = value(&(10, Role::Direct(9)));
fn main() {
    let _ = 1 / ((FIRST == 9) as i32);
}
