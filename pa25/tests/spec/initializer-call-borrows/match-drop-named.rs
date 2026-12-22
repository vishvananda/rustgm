struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
const INPUT: Role = Role::Direct(11);
const N: u16 = match INPUT {
    Role::Direct(n) => n,
    Role::Stored(_) => 0,
};
fn main() {
    let _ = 1 / ((N == 11) as i32);
}
