struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
const INPUT: Role = Role::Stored(DropMe);
const N: u16 = match INPUT {
    Role::Direct(n) => n,
    Role::Stored(_) => 0,
};
fn main() {
    let _ = N;
}
