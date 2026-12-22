struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
const fn make() -> Role { Role::Direct(11) }
const N: u16 = match make() {
    Role::Direct(n) => n,
    Role::Stored(_) => 0,
};
fn main() {
    let _ = N;
}
